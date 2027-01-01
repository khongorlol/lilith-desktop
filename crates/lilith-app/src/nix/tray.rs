//! The tray / menu-bar icon and its menu (main.js buildMenu, the same items and ids as menu.rs on Windows, so picks
//! go through menu::pick). Rebuilt whenever what it shows changes. Linux: on a GTK thread of its own (the tray is
//! an AppIndicator); macOS: on the main thread.
use crate::menu::{self, *};
use lilith_core::settings as cfg;
use lilith_life::i18n::t;
use std::sync::atomic::Ordering::SeqCst;
use tray_icon::menu::{CheckMenuItem, IsMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};

fn icon() -> Option<tray_icon::Icon> {
    static PNG: &[u8] = include_bytes!("../../assets/icon.png");   // original art (crescent + sparkle), no game artwork
    let mut r = png::Decoder::new(std::io::Cursor::new(PNG));
    r.set_transformations(png::Transformations::EXPAND | png::Transformations::ALPHA);
    let mut r = r.read_info().ok()?;
    let mut buf = vec![0; r.output_buffer_size()];
    let info = r.next_frame(&mut buf).ok()?;
    buf.truncate(info.buffer_size());
    if info.color_type != png::ColorType::Rgba { return None; }
    tray_icon::Icon::from_rgba(buf, info.width, info.height).ok()
}

/// What the menu shows now; it is rebuilt when this changes.
fn key() -> String {
    let s = super::SHARED.get();
    let (tucked, pajamas, driving) = s.map_or((false, false, false), |s| (s.tucked.load(SeqCst), s.pajamas.load(SeqCst), s.driving.load(SeqCst)));
    let files = s.map(|s| s.files.lock().unwrap().0.clone()).unwrap_or_default();
    format!("{}|{tucked}|{pajamas}|{driving}|{files:?}|{}", GEN.load(SeqCst), super::monitors_cached().len())
}

fn build() -> Menu {
    let s = menu::get();
    let lang = str_of(&s, "lang");
    let tr = |k: &str| t(&lang, k, &[]);
    let sh = super::SHARED.get();
    let (tucked, pajamas, driving) = sh.map_or((false, false, false), |s| (s.tucked.load(SeqCst), s.pajamas.load(SeqCst), s.driving.load(SeqCst)));
    let files = sh.map(|s| s.files.lock().unwrap().0.clone()).unwrap_or_default();
    let item = |id: usize, text: &str| MenuItem::with_id(id.to_string(), text, true, None);
    let check = |id: usize, text: &str, on: bool| CheckMenuItem::with_id(id.to_string(), text, true, on, None);
    let off = |text: &str| MenuItem::new(text, false, None);
    let sub = |text: &str, items: &[&dyn IsMenuItem]| Submenu::with_items(text, true, items).unwrap();
    let sep = PredefinedMenuItem::separator;

    let m = Menu::new();
    let _ = m.append(&item(ID_TUCK, &tr(if tucked { "m.wake" } else { "m.tuck" })));
    let open: Vec<MenuItem> = OPEN.iter().enumerate().map(|(i, (_, k))| item(ID_OPEN + i, &tr(k))).collect();
    let _ = m.append(&sub(&tr("m.open"), &open.iter().map(|i| i as &dyn IsMenuItem).collect::<Vec<_>>()));
    let fm: Vec<MenuItem> = if files.is_empty() { vec![off(&tr("m.filesNone"))] } else {
        files.iter().enumerate().map(|(i, (p, edit))| {
            let f = std::path::Path::new(p);
            item(ID_FILES + i, &format!("{}  {}   {}", if *edit { '✎' } else { '·' }, f.file_name().map_or(p.clone(), |n| n.to_string_lossy().into_owned()), f.parent().map_or(String::new(), |d| d.display().to_string())))
        }).collect()
    };
    let _ = m.append(&sub(&tr("m.files"), &fm.iter().map(|i| i as &dyn IsMenuItem).collect::<Vec<_>>()));
    let _ = m.append(&item(ID_TALK, &tr("m.talk")));
    // Drive mode: Claude's raw output, and which folder "/cc" works in
    let cc = Submenu::new("Claude Drive (Ctrl+Alt+K)", true);
    let _ = cc.append(&item(ID_PANEL, "Claude panel (raw output)"));
    let _ = cc.append(&sep());
    let cur = str_of(&s, "ccDir");
    let dirs = cc_dirs(&s);
    for (i, d) in dirs.iter().enumerate() { let _ = cc.append(&check(ID_CC_DIR + i, d, *d == cur)); }
    if dirs.is_empty() { let _ = cc.append(&off("(home folder)")); }
    let _ = cc.append(&item(ID_CC_PICK, "Pick folder..."));
    let _ = cc.append(&item(ID_CC_NEW, "New session in this folder"));
    if driving { let _ = cc.append(&sep()); let _ = cc.append(&item(ID_STOP_CC, "Stop Claude (Drive)")); }
    let _ = m.append(&cc);
    let _ = m.append(&check(ID_CASUAL, &tr("m.casual"), !pajamas));
    let _ = m.append(&check(ID_PAJAMAS, &tr("m.pajamas"), pajamas));
    let _ = m.append(&sep());

    let set_m = Submenu::new(tr("m.settings"), true);
    let screen = Submenu::new(tr("m.screen"), true);
    let disp = cfg::display_choice(&s);
    let _ = screen.append(&check(ID_SCREEN, &tr("m.primary"), disp == "primary"));
    let _ = screen.append(&check(ID_SCREEN + 1, &tr("m.largest"), disp == "largest"));
    let _ = screen.append(&sep());
    let mons = super::monitors_cached();
    let ds = super::displays(&mons);
    let primary = mons.iter().position(|m| m.primary).unwrap_or(0).to_string();
    for (i, d) in ds.iter().enumerate() { let _ = screen.append(&check(ID_SCREEN + 10 + i, &cfg::display_label(d, i, &primary), disp == i.to_string())); }
    let _ = set_m.append(&screen);
    let size = Submenu::new(tr("m.size"), true);
    for (i, (k, f)) in cfg::SIZES.iter().enumerate() {
        let label = t(&lang, "m.sizeItem", &[("s", &tr(&format!("size.{k}"))), ("pct", &((f * 100.0).round() as i32).to_string())]);
        let _ = size.append(&check(ID_SIZE + i, &label, str_of(&s, "size") == *k));
    }
    let _ = set_m.append(&size);
    let lname = cfg::LANGS.iter().find(|l| l.0 == lang).map_or("English", |l| l.1);
    let langs = Submenu::new(t(&lang, "m.language", &[("l", lname)]), true);
    for (i, (tag, name, _)) in cfg::LANGS.iter().enumerate() { let _ = langs.append(&check(ID_LANG + i, name, lang == *tag)); }
    let _ = set_m.append(&langs);
    let voice = Submenu::new(tr("m.voice"), true);
    let (eff, paired) = (cfg::effective_voice(&s), cfg::voice_for(&lang));
    for (i, v) in VOICES.iter().enumerate() {
        if paired.is_none_or(|p| p == *v || *v == "off") { let _ = voice.append(&check(ID_VOICE + i, &tr(&format!("v.{v}")), eff == *v)); }
    }
    let _ = set_m.append(&voice);
    let q = Submenu::new(tr("m.quality"), true);
    for (i, v) in QUALITIES.iter().enumerate() { let _ = q.append(&check(ID_QUALITY + i, &tr(&format!("q.{v}")), str_of(&s, "quality") == *v)); }
    let _ = set_m.append(&q);
    let fps = Submenu::new("Frame rate", true);
    for (i, v) in FPS_CHOICES.iter().enumerate() { let _ = fps.append(&check(ID_FPS + i, &format!("{v} fps"), fps_of(&s) == *v)); }
    let _ = set_m.append(&fps);
    for (i, (k, label)) in FLAGS.iter().enumerate() { let _ = set_m.append(&check(ID_FLAG + i, &tr(label), flag(&s, k))); }
    let ch = Submenu::new(tr("m.chatter"), true);
    for (i, v) in CHATTERS.iter().enumerate() { let _ = ch.append(&check(ID_CHATTER + i, &tr(&format!("chatter.{v}")), str_of(&s, "chatter") == *v)); }
    let _ = set_m.append(&ch);
    let who = s.get("profile").and_then(lilith_core::profile::clean).map(|p| p.name);
    let _ = set_m.append(&item(ID_ABOUT, &who.map_or_else(|| tr("m.about"), |n| t(&lang, "m.aboutName", &[("name", &n)]))));
    let _ = set_m.append(&check(ID_HOOK, &tr("m.hook"), flag(&s, "claudeHook")));
    let _ = set_m.append(&item(ID_RESET, &tr("m.reset")));
    let _ = set_m.append(&item(ID_FILE, &tr("m.file")));
    let _ = m.append(&set_m);
    let _ = m.append(&sep());
    let demo = Submenu::new(tr("m.demo"), true);
    for (i, k) in ["m.demoTour", "m.demoReel", "m.demoStop"].iter().enumerate() { let _ = demo.append(&item(ID_DEMO + i, &tr(k))); }
    let _ = demo.append(&item(ID_DEMO + 3, "Animation debugger"));
    let _ = m.append(&demo);
    let _ = m.append(&item(ID_COPY_LOG, &tr("m.copyLog")));
    let _ = m.append(&item(ID_UPDATE, "Check for updates"));
    let _ = m.append(&item(ID_QUIT, &tr("m.quit")));
    m
}

pub struct Tray {
    #[cfg(target_os = "macos")]
    icon: tray_icon::TrayIcon,
    #[cfg(target_os = "macos")]
    key: String,
}

impl Tray {
    #[cfg(target_os = "macos")]
    pub fn start() -> Option<Tray> {
        let key = key();
        let mut b = tray_icon::TrayIconBuilder::new().with_tooltip("Lilith 2").with_menu(Box::new(build()));
        if let Some(i) = icon() { b = b.with_icon(i); }
        match b.build() { Ok(icon) => Some(Tray { icon, key }), Err(e) => { super::log(&format!("tray icon not added: {e}")); None } }
    }
    #[cfg(target_os = "macos")]
    pub fn refresh(&mut self) {
        let k = key();
        if k != self.key { self.key = k; self.icon.set_menu(Some(Box::new(build()))); }
    }

    #[cfg(target_os = "linux")]
    pub fn start() -> Option<Tray> {
        std::thread::Builder::new().name("tray".into()).spawn(|| {
            if let Err(e) = gtk::init() { super::log(&format!("tray: no GTK ({e})")); return; }
            let mut b = tray_icon::TrayIconBuilder::new().with_tooltip("Lilith 2").with_menu(Box::new(build()));
            if let Some(i) = icon() { b = b.with_icon(i); }
            let tray = match b.build() { Ok(t) => t, Err(e) => { super::log(&format!("tray icon not added: {e}")); return; } };
            let mut k = key();
            gtk::glib::timeout_add_local(std::time::Duration::from_millis(700), move || {
                let now = key();
                if now != k { k = now; tray.set_menu(Some(Box::new(build()))); }
                gtk::glib::ControlFlow::Continue
            });
            gtk::main();
        }).ok()?;
        Some(Tray {})
    }
    #[cfg(target_os = "linux")]
    pub fn refresh(&mut self) {}
}
