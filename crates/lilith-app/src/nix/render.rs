//! Render thread on Linux / macOS: win.rs render_loop with the platform calls swapped (os::place for SetWindowPos,
//! os::cursor for GetCursorPos, the cached monitors for work areas), and the bar, level pill, chat box and cards
//! drawn in her window instead of windows of their own.
//! shortcut: this loop mirrors win.rs render_loop line for line; a behaviour change there needs the same change
//! here until both share one loop behind a small platform trait.
use super::gpu::Gfx;
use super::ui::{self, inside, Ui};
use super::{os, panel_add, Ev, Key, Shared, R};
use crate::{motion, pet, rig};
use std::sync::atomic::{AtomicI32, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub static QUALITY: AtomicI32 = AtomicI32::new(0);
const TUCK_FADE: f64 = 0.25;   // s: fade out, move the window at TUCK_MOVE, fade back in
const TUCK_MOVE: f64 = 0.42;
const POOF_HIDE: f64 = 0.15;
const SIT_HEADROOM: f64 = 0.2;   // main.js: extra headroom while sitting, as a fraction of her height
const POOF_FADE: f64 = 0.25;
const CHAT_IDLE: f64 = 10.0;   // the chat box closes itself after 10 s without typing

fn log(s: &str) { super::log_line(s) }

/// The monitor her window is on now (work area and scale).
fn mon_at(x: i32, y: i32, w: u32, h: u32) -> super::Monitor {
    let mons = super::monitors_cached();
    mons.get(super::monitor_at(&mons, x + w as i32 / 2, y + h as i32 / 2)).cloned()
        .unwrap_or(super::Monitor { rect: R { left: 0, top: 0, right: 1920, bottom: 1080 }, work: R { left: 0, top: 0, right: 1920, bottom: 1080 }, scale: 1.0, primary: true })
}
fn work_area(s: &Shared, w: u32, h: u32) -> R { mon_at(s.win_x.load(SeqCst), s.win_y.load(SeqCst), w, h).work }

/// Tucked window for her h px tall window centred at cx: most of her past the free screen edge. (rect, right edge)
fn tuck_rect(cx: i32, cy: i32, h: i32) -> (R, bool) {
    let mons = super::monitors_cached();
    let ds = super::displays(&mons);
    let i = super::monitor_at(&mons, cx, cy);
    let (m, d) = (&mons[i], &ds[i]);
    let cx_dip = d.work_area.x + (cx - m.work.left) as f64 / m.scale;
    let r = lilith_core::settings::tuck_bounds(&ds, d, h as f64 / m.scale, cx_dip);
    let left = m.work.left + ((r.x - d.work_area.x) * m.scale).round() as i32;
    (R { left, top: m.work.bottom - h, right: left + (r.width * m.scale).round() as i32, bottom: m.work.bottom }, r.x + r.width / 2.0 > d.work_area.x + d.work_area.width / 2.0)
}

fn untuck_rect(x: i32, y: i32, w: i32, h: i32) -> R {
    let mons = super::monitors_cached();
    let wa = mons[super::monitor_at(&mons, x + w / 2, y + h / 2)].work;
    let x = x.clamp(wa.left, (wa.right - w).max(wa.left));
    let y = y.clamp(wa.top, (wa.bottom - h).max(wa.top));
    R { left: x, top: y, right: x + w, bottom: y + h }
}

fn local_hour() -> u32 { use chrono::Timelike; chrono::Local::now().hour() }

/// main.js desk: how many things are on your desktop, for her first comment. Only the count.
fn desk_count() -> Option<usize> {
    // macOS guards ~/Desktop behind a privacy prompt, and read_dir waits on it with her not yet drawn: skip it there
    if cfg!(target_os = "macos") { return None; }
    let d = std::process::Command::new("xdg-user-dir").arg("DESKTOP").output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .filter(|p| !p.is_empty()).map(std::path::PathBuf::from).unwrap_or_else(|| super::home().join("Desktop"));
    let r = std::fs::read_dir(d).ok()?;
    Some(r.flatten().filter(|e| { let n = e.file_name().to_string_lossy().to_lowercase(); !n.starts_with('.') && n != "desktop.ini" }).count())
}

/// main.js noteFile: a Read / Edit / Write hook event's file, newest first, ten at most; an edit marks it.
fn note_file(files: &Mutex<(Vec<(String, bool)>, String)>, evt: &serde_json::Value) {
    let mut g = files.lock().unwrap();
    if let Some(c) = evt["cwd"].as_str().filter(|c| !c.is_empty()) { g.1 = c.to_owned(); }
    let tool = evt["tool_name"].as_str().unwrap_or("");
    let Some(p) = evt["tool_input"]["file_path"].as_str().filter(|_| evt["hook_event_name"] == "PreToolUse" && ["Edit", "Write", "Read", "Notebook"].iter().any(|k| tool.contains(k))) else { return };
    let base = if g.1.is_empty() { super::home().to_string_lossy().into_owned() } else { g.1.clone() };
    let full = std::path::Path::new(&base).join(p).to_string_lossy().into_owned();
    let edit = !tool.contains("Read") || g.0.iter().any(|f| f.0 == full && f.1);
    g.0.retain(|f| f.0 != full);
    g.0.insert(0, (full, edit));
    g.0.truncate(10);
}

/// The desktop around her, polled on its own thread (desk.rs watch): windows to stand on and the app in front.
type Watch = Arc<Mutex<(Vec<lilith_core::settings::WinRect>, Option<super::Fg>)>>;
fn desk_watch(me: u64) -> Watch {
    let w: Watch = Default::default();
    let out = w.clone();
    std::thread::spawn(move || {
        let mut n = 0u32;
        loop {
            let wins = os::windows(me);
            let fg = (n % 7 == 0).then(|| os::foreground(me));
            if let Ok(mut g) = out.lock() { g.0 = wins; if let Some(f) = fg { g.1 = f; } }
            n = n.wrapping_add(1);
            std::thread::sleep(std::time::Duration::from_millis(150));
        }
    });
    w
}

/// Upload decoded pages; the CPU pixels are dropped right after (only the coarse hit-test mask stays).
fn upload(gfx: &mut Gfx, rig: &mut rig::Rig) -> Result<usize, String> {
    let mut n = 0;
    for (i, p) in rig.pages.iter_mut().enumerate() {
        let Some(p) = p else { continue };
        if let Some(bc) = p.bc3.take() { gfx.set_texture_bc3(i, &bc).map_err(|e| format!("texture: {e}"))?; }
        else if let Some(mut px) = p.rgba.take() { gfx.set_texture(i, p.w, p.h, &mut px).map_err(|e| format!("texture: {e}"))?; }
        n += 1;
    }
    Ok(n)
}

/// The chat box or a card, drawn in her window (chatbox.rs / cardbox.rs on Windows).
enum FormKind { Chat, Card(pet::opening::CardReq) }
struct Form { kind: FormKind, text: String, month: u32, day: u32, typed: Instant, hit: FormHit }
#[derive(Default)]
struct FormHit { rect: [f32; 4], buttons: Vec<([f32; 4], String)>, spin: Vec<([f32; 4], usize, i32)> }

impl Form {
    fn new(kind: FormKind, initial: &str) -> Form {
        let (text, month, day) = match &kind {
            FormKind::Card(r) => match &r.card { pet::opening::Card::Text { value, .. } => (value.clone(), 1, 1), pet::opening::Card::Birthday { month, day } => (String::new(), (*month).clamp(1, 12), (*day).clamp(1, 31)), _ => (String::new(), 1, 1) },
            FormKind::Chat => (initial.to_owned(), 1, 1),
        };
        Form { kind, text, month, day, typed: Instant::now(), hit: FormHit::default() }
    }
    fn chat(&self) -> bool { matches!(self.kind, FormKind::Chat) }
    /// Enter: the chat line, the field / birthday, or the first button.
    fn ok(&self) -> Option<String> {
        match &self.kind {
            FormKind::Chat => Some(self.text.trim().to_owned()).filter(|t| !t.is_empty()),
            FormKind::Card(r) => match &r.card {
                pet::opening::Card::Text { .. } => Some(self.text.clone()),
                pet::opening::Card::Birthday { .. } => Some(format!("{:02}-{:02}", self.month, self.day)),
                pet::opening::Card::Buttons(b) => b.first().map(|x| x.1.clone()),
            },
        }
    }
    fn typed(&mut self, t: &str) {
        let (number, max) = match &self.kind { FormKind::Card(r) => match &r.card { pet::opening::Card::Text { number, .. } => (*number, if *number { 3 } else { 32 }), _ => return }, FormKind::Chat => (false, 1000) };
        for c in t.chars() { if self.text.chars().count() < max && (!number || c.is_ascii_digit()) { self.text.push(c); } }
        self.typed = Instant::now();
    }

    /// Draw it in the window (w x h px) and keep where its parts landed. head: px y of her hair's top.
    /// bottom: where the chat box's bottom may go (above the bar); cards keep their own place.
    fn draw(&mut self, ui: &mut Ui, w: f32, h: f32, dpi: f32, blink: bool, bottom: f32) {
        let px = |v: f32| (v * dpi).round();
        let mut hit = FormHit::default();
        match &self.kind {
            FormKind::Chat => {
                let ww = px(300.0).min(w - 8.0);
                let (x0, y0) = ((w - ww) / 2.0, (bottom - px(34.0)).max(px(4.0)).round());
                let r = [x0, y0, x0 + ww, y0 + px(34.0)];
                ui.panel(r, dpi);
                ui.field([r[0] + px(5.0), r[1] + px(5.0), r[2] - px(5.0), r[3] - px(5.0)], dpi, &self.text, "", blink);
                hit.rect = r;
            }
            FormKind::Card(req) => {
                let ww = px(330.0).min(w - 8.0);
                let (pad, row) = (px(10.0), px(30.0));
                let x0 = ((w - ww) / 2.0).round();
                let half = (ww - 3.0 * pad) / 2.0;
                // lay out top-down from 0, then shift so the bottom sits 12 px above her feet
                let mut items: Vec<(u8, [f32; 4], String, bool)> = vec![];   // kind: 0 error text, 1 field, 2 button, 3 month, 4 day
                let mut top = pad;
                if !req.error.is_empty() { items.push((0, [x0 + pad, top, x0 + ww - pad, top + px(20.0)], req.error.clone(), false)); top += px(24.0); }
                match &req.card {
                    pet::opening::Card::Text { skip, .. } => {
                        items.push((1, [x0 + pad, top, x0 + ww - pad, top + row], String::new(), false));
                        top += row + pad;
                        if *skip {
                            items.push((2, [x0 + pad, top, x0 + pad + half, top + row], req.ok.clone(), true));
                            items.push((2, [x0 + 2.0 * pad + half, top, x0 + ww - pad, top + row], req.skip.clone(), false));
                        } else { items.push((2, [x0 + pad, top, x0 + ww - pad, top + row], req.ok.clone(), true)); }
                        top += row + pad;
                    }
                    pet::opening::Card::Birthday { .. } => {
                        items.push((3, [x0 + pad, top, x0 + pad + half, top + row], String::new(), false));
                        items.push((4, [x0 + 2.0 * pad + half, top, x0 + ww - pad, top + row], String::new(), false));
                        top += row + pad;
                        items.push((2, [x0 + pad, top, x0 + pad + half, top + row], req.ok.clone(), true));
                        items.push((2, [x0 + 2.0 * pad + half, top, x0 + ww - pad, top + row], req.skip.clone(), false));
                        top += row + pad;
                    }
                    pet::opening::Card::Buttons(b) => {
                        // short labels two to a row; question buttons are long: one per row
                        let wide = b.iter().any(|x| x.0.chars().count() > 18);
                        for (i, (label, _)) in b.iter().enumerate() {
                            if wide { items.push((2, [x0 + pad, top, x0 + ww - pad, top + row], label.clone(), i == 0)); top += row + pad / 2.0; }
                            else {
                                let l = if i % 2 == 0 { x0 + pad } else { x0 + 2.0 * pad + half };
                                items.push((2, [l, top, l + half, top + row], label.clone(), i == 0));
                                if i % 2 == 1 || i + 1 == b.len() { top += row + pad / 2.0; }
                            }
                        }
                        top += pad / 2.0;
                    }
                }
                let hh = top + 2.0;
                let y0 = ((h - px(12.0)) - hh).max(2.0).round();
                let sh = |r: [f32; 4]| [r[0], r[1] + y0, r[2], r[3] + y0];
                hit.rect = [x0, y0, x0 + ww, y0 + hh];
                ui.panel(hit.rect, dpi);
                let answers: Vec<String> = match &req.card { pet::opening::Card::Buttons(b) => b.iter().map(|x| x.1.clone()).collect(), _ => vec![] };
                let mut bi = 0;
                let placeholder = match &req.card { pet::opening::Card::Text { placeholder, .. } => placeholder.clone(), _ => String::new() };
                for (k, r, label, default) in items {
                    let r = sh(r);
                    match k {
                        0 => { ui.label(&label, r[0], r[1], r[2] - r[0], 13.0 * dpi, 0xc04040); }
                        1 => ui.field(r, dpi, &self.text, &placeholder, blink),
                        2 => {
                            ui.button(r, dpi, &label, default, false);
                            let a = if answers.is_empty() { if default { "ok".into() } else { "skip".into() } } else { answers.get(bi).cloned().unwrap_or_default() };
                            bi += 1;
                            hit.buttons.push((r, a));
                        }
                        _ => {   // a number with - and + (month 1..12, day 1..31)
                            let (v, idx) = if k == 3 { (self.month, 0) } else { (self.day, 1) };
                            let bw = px(28.0);
                            ui.field([r[0] + bw, r[1], r[2] - bw, r[3]], dpi, &format!("{v:02}"), "", false);
                            let (m, p) = ([r[0], r[1], r[0] + bw - px(2.0), r[3]], [r[2] - bw + px(2.0), r[1], r[2], r[3]]);
                            ui.button(m, dpi, "-", false, false);
                            ui.button(p, dpi, "+", false, false);
                            hit.spin.push((m, idx, -1));
                            hit.spin.push((p, idx, 1));
                        }
                    }
                }
            }
        }
        self.hit = hit;
    }
}

/// Where a press on the form landed: Some(answer) sends it; None keeps the form.
fn form_click(f: &mut Form, x: f32, y: f32) -> Option<String> {
    if let Some((_, a)) = f.hit.buttons.iter().find(|b| inside(&b.0, x, y)) {
        return match a.as_str() { "ok" => f.ok(), a => Some(a.to_owned()) };
    }
    if let Some(&(_, idx, d)) = f.hit.spin.iter().find(|s| inside(&s.0, x, y)) {
        if idx == 0 { f.month = ((f.month as i32 - 1 + d).rem_euclid(12) + 1) as u32; } else { f.day = ((f.day as i32 - 1 + d).rem_euclid(31) + 1) as u32; }
    }
    None
}

/// Wheel over her (win.rs wheel): volume in 5 % steps, or Ctrl / Cmd: her size. Returns the pill's label and fill.
fn wheel(s: &Shared, notches: i32, ctrl: bool) -> (String, f32) {
    use lilith_core::settings::SIZES;
    let set = crate::menu::get();
    let lang = crate::menu::str_of(&set, "lang");
    let t = |k: &str| lilith_life::i18n::t(&lang, k, &[]);
    if ctrl {
        use lilith_core::settings::{SIZE_MAX, SIZE_MIN};
        let preset = SIZES.iter().find(|(k, _)| *k == crate::menu::str_of(&set, "size")).map_or(0.45, |(_, f)| *f);
        let cur = set.get("sizeFrac").and_then(|v| v.as_f64()).filter(|f| (SIZE_MIN..=SIZE_MAX).contains(f)).unwrap_or(preset);
        let f = (cur * 1.08f64.powi(notches)).clamp(SIZE_MIN, SIZE_MAX);
        let f = (f * 1000.0).round() / 1000.0;
        if f != cur {
            crate::menu::set_value("sizeFrac", f.into());
            let near = SIZES.iter().min_by(|a, b| (a.1 - f).abs().total_cmp(&(b.1 - f).abs())).unwrap().0;
            crate::menu::set_value("size", near.into());
            s.size_req.store(true, SeqCst);
        }
        (format!("{} {}%", t("m.size"), (f * 100.0).round()), ((f - SIZE_MIN) / (SIZE_MAX - SIZE_MIN)) as f32)
    } else {
        let v = (volume_of(&set) as i32 + 5 * notches).clamp(0, 100);
        crate::menu::set_value("volume", v.into());
        (if v == 0 { format!("{}: {}", t("m.voice"), t("v.off")) } else { format!("{} {v}%", t("m.voice")) }, v as f32 / 100.0)
    }
}

fn volume_of(set: &lilith_core::settings::Settings) -> u32 { set.get("volume").and_then(|v| v.as_f64()).unwrap_or(100.0).clamp(0.0, 100.0) as u32 }

/// main.js demo-frame: rig.frame set -> a window that keeps her scale, right edge kept, bottom on the floor;
/// None -> back to the standing window.
fn reframe(s: &Shared, rig: &rig::Rig, gfx: &mut Gfx, (w, h): (&mut u32, &mut u32), normal: &mut Option<R>, (nw, nh): (u32, u32)) -> Result<(), String> {
    let r = match rig.frame {
        Some(f) => {
            let cur = R { left: s.win_x.load(SeqCst), top: s.win_y.load(SeqCst), right: s.win_x.load(SeqCst) + *w as i32, bottom: s.win_y.load(SeqCst) + *h as i32 };
            let n = *normal.get_or_insert(cur);
            let u = rig.units_per_px(nw as f64, nh as f64);
            let wa = work_area(s, *w, *h);
            let fw = ((f[2] as f64 / u).round() as i32).min(wa.right - wa.left);
            let fh = ((f[3] as f64 * rig::HEAD / u).round() as i32).min(wa.bottom - wa.top);
            let x = (n.right - fw).max(wa.left).min(wa.right - fw);
            R { left: x, top: wa.bottom - fh, right: x + fw, bottom: wa.bottom }
        }
        None => match normal.take() { Some(n) => n, None => return Ok(()) },
    };
    log(&format!("frame {} -> {},{} {}x{}", if rig.frame.is_some() { "wide" } else { "standing" }, r.left, r.top, r.right - r.left, r.bottom - r.top));
    os::place(&s.window, r.left, r.top, Some(((r.right - r.left) as u32, (r.bottom - r.top) as u32)));
    s.win_x.store(r.left, SeqCst);
    s.win_y.store(r.top, SeqCst);
    (*w, *h) = ((r.right - r.left) as u32, (r.bottom - r.top) as u32);
    gfx.resize(*w, *h)
}

/// The Gfx of one start; its surface goes back to Shared for the next start (a reload or a retry).
struct Back<'a>(&'a Shared, Gfx);
impl Drop for Back<'_> { fn drop(&mut self) { if let Some(sf) = self.1.take_surface() { *self.0.surface.lock().unwrap() = Some(sf); } } }
impl std::ops::Deref for Back<'_> { type Target = Gfx; fn deref(&self) -> &Gfx { &self.1 } }
impl std::ops::DerefMut for Back<'_> { fn deref_mut(&mut self) -> &mut Gfx { &mut self.1 } }

/// stability.js startup steps around render_loop: try again, then at low quality, then give up with the error.
pub fn run(s: Arc<Shared>) {
    let mut fails = 0;
    let err = loop {
        let t = Instant::now();
        let e = match render_loop(&s) { Ok(true) => { fails = 0; continue; } Ok(false) => break None, Err(e) => e };
        log(&format!("render: {e}"));
        if t.elapsed().as_secs() > 60 { fails = 0; }
        fails += 1;
        if s.quit.load(SeqCst) { break None; }
        match lilith_core::stability::startup_step(fails) {
            lilith_core::stability::StartupStep::Reload => {}
            lilith_core::stability::StartupStep::Low => { QUALITY.store(-1, SeqCst); }
            lilith_core::stability::StartupStep::Fatal => break Some(e),
        }
        std::thread::sleep(std::time::Duration::from_millis(1500));
    };
    if let Some(e) = err { *s.error.lock().unwrap() = Some(e); }
    s.quit.store(true, SeqCst);
    let _ = s.proxy.send_event(super::UserEv::Quit);
}

fn render_loop(s: &Shared) -> Result<bool, String> {
    s.reload.store(false, SeqCst);
    // the standing window's size from the settings (every start and reload places the window at it)
    let (b, _, _) = super::initial_bounds(&super::monitors_cached(), &crate::menu::get());
    let (w, h) = ((b.right - b.left) as u32, (b.bottom - b.top) as u32);
    let (mut w, mut normal_w) = (w, w);
    let (mut h, mut normal_h) = (h, h);
    let mut normal_rect: Option<R> = None;
    let mut act_tuck_at = std::env::args().collect::<Vec<_>>().windows(2).any(|a| a[0] == "--act" && a[1] == "tuck").then(Instant::now);
    let mut desk_check = Some(Instant::now());
    crate::menu::FPS.store(crate::menu::fps_of(&crate::menu::get()), SeqCst);
    let mut next_frame = Instant::now();   // frame-rate cap (win.rs): when the next frame may start
    let mut bubble_hit: Option<ui::BubbleHit> = None;
    let (mut chip_scroll, mut chip_key) = (0.0f32, String::new());
    let mut skip_up = false;
    let mut poof = 9.0f64;
    let (mut sparks, mut spark_t, mut burst_req): (Vec<crate::motion::Sparkle>, f64, bool) = (vec![], 9.0, false);
    let mut spark_rng = lilith_life::Rng(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(7, |d| d.as_nanos() as u64) | 1);
    let (mut sit_px, mut sit_up) = (0i32, 0i32);
    let t0 = Instant::now();
    let mut scale_tex = rig::texture_scale(h as f64, QUALITY.load(SeqCst));
    let rip = super::rip_dir();
    let mut rig = rig::Rig::load(&rip, scale_tex)?;
    let surface = s.surface.lock().unwrap().take();
    let mut gfx = Back(s, Gfx::new(&s.instance, surface, w, h).map_err(|e| format!("GPU: {e}"))?);
    log(&format!("gpu {}", gfx.info));
    let n = upload(&mut gfx, &mut rig)?;
    log(&format!("loaded {n}/{} pages at {}% in {} ms", rig.pages.len(), scale_tex * 100.0, t0.elapsed().as_millis()));
    let mut ui = Ui::new();

    let mut dpi;
    let mut last = Instant::now();
    let mut prev_pos = (s.win_x.load(SeqCst), s.win_y.load(SeqCst));
    let mut fall: Option<(motion::Fall, i32, Option<u64>)> = None;
    let mut grow: Option<(f64, f64, u32, u32)> = None;
    let mut move_at_present: Option<(i32, i32, i32, i32)> = None;
    let mut size_from: Option<u32> = None;
    let mut drop_at: Option<Instant> = None;
    let mut size_want = false;
    let mut tex_rx: Option<std::sync::mpsc::Receiver<(u32, usize, rig::Page)>> = None;
    let mut perch: Option<(u64, i32)> = None;
    let mut wins: Vec<lilith_core::settings::WinRect> = vec![];
    let mut drop_now = false;
    let desk = desk_watch(s.xid.load(SeqCst));
    let (mut desk_t, mut fg_t) = (Instant::now(), Instant::now());
    let mut last_fg: Option<super::Fg> = None;
    let (mut fg_kind, mut fg_private, mut fg_told, mut fg_since) = (None::<&'static str>, false, false, Instant::now());
    let mut fg_said: std::collections::HashMap<&'static str, Instant> = std::collections::HashMap::new();
    let mut hover = false;
    let mut hit_on = None::<bool>;   // what the window's click-through was last set to
    let mut pressed = false;
    let mut frames = 0u32;
    let mut stat_t = Instant::now();
    let mut worst = 0f64;
    let seed = t0.elapsed().as_nanos() as u64 ^ std::process::id() as u64;
    let data_dir = Some(super::data_dir());
    let mut set = crate::menu::get();
    let mut lang = crate::menu::str_of(&set, "lang");
    let talk = crate::talk::Talk::load(&rip, data_dir.as_deref(), &lang, seed);
    log(&format!("dialogue: {} lines ({lang})", talk.lines.by_id.len()));
    let mut pet = pet::Pet::new(seed, talk);
    let mut gen = crate::menu::GEN.load(SeqCst);
    let persona_of = |talk: &crate::talk::Talk, set: &lilith_core::settings::Settings| {
        let lang = crate::menu::str_of(set, "lang");
        let lname = lilith_core::settings::LANGS.iter().find(|l| l.0 == lang).map_or("English", |l| l.1);
        let profile = set.get("profile").and_then(lilith_core::profile::clean);
        let user = profile.as_ref().map_or_else(|| { let u = super::user_name(); if u.is_empty() { "you".into() } else { u } }, |p| p.name.clone());
        let lines: Vec<String> = talk.lines.by_id.values().map(|l| l.text.clone()).collect();
        crate::chat::persona(&user, lname, &lilith_core::profile::persona_lines(profile.as_ref()), &lines)
    };
    let mut persona = persona_of(&pet.talk, &set);
    pet.langs = lilith_core::settings::LANGS.iter().filter(|l| l.0 == "en" || rip.join("dialogue").join(format!("lines_{}.json", l.0)).exists()).map(|l| (l.0.to_owned(), l.1.to_owned())).collect();
    let mut history: Vec<serde_json::Value> = vec![];
    let (mut chat_turn, mut chat_mode, mut chat_user) = (0u64, None::<bool>, String::new());
    let (chat_tx, chat_rx) = std::sync::mpsc::channel::<(u64, crate::chat::ChatEv)>();
    let model = Arc::new(Mutex::new(None::<String>));
    let mut last_hook: Option<Instant> = None;
    let mut day = lilith_core::day::Day::new(data_dir.as_ref().map(|d| d.join("day.json")),
        || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_millis() as f64));
    let mut day_save_t = Instant::now();
    let mut drive: Option<crate::drive::Drive> = None;
    let (drive_tx, drive_rx) = std::sync::mpsc::channel::<crate::drive::DriveEv>();
    let mut asks: std::collections::VecDeque<(String, String, serde_json::Value)> = Default::default();
    let mut asking: Option<(String, String, serde_json::Value, Instant)> = None;
    let mut session_ok: std::collections::HashSet<String> = Default::default();
    let (mut turn_log, mut drive_text, mut narrate_turn) = (lilith_cc::TurnLog::default(), String::new(), 0u64);
    let mut last_song: Option<pet::Song> = None;
    // in-window UI (Windows: windows of their own)
    let mut bar: Option<([f32; 4], Vec<[f32; 4]>)> = None;   // the open right-click bar: whole rect and buttons, window px
    let mut bar_open = false;
    let mut away_t = Instant::now();   // the cursor has been off her window since
    let mut pill: Option<(String, f32, Instant)> = None;
    let mut form: Option<Form> = None;
    let mut card_open = false;
    let apply = |pet: &mut pet::Pet, set: &lilith_core::settings::Settings| {
        use crate::menu::{flag, str_of};
        pet.day_cycle = flag(set, "dayCycle");
        pet.clock_clothes = flag(set, "clockClothes");
        pet.listen = flag(set, "listen");
        pet.talk.voice = lilith_core::settings::effective_voice(set).to_owned();
        pet.talk.audio.volume = volume_of(set) as f32 / 100.0;
        pet.talk.chatter = str_of(set, "chatter");
        let profile = set.get("profile").and_then(lilith_core::profile::clean);
        pet.talk.name = profile.as_ref().map(|p| p.name.clone());
        pet.adult = profile.as_ref().is_none_or(|p| p.age.is_none_or(|a| a >= 18));
        pet.talk.adult = pet.adult;
        pet.birthday = profile.as_ref().and_then(|p| p.birthday.clone());
        pet.since_ms = set.get("since").and_then(|v| v.as_f64()).unwrap_or(0.0) as i64;
        s.window.set_window_level(if flag(set, "alwaysOnTop") { winit::window::WindowLevel::AlwaysOnTop } else { winit::window::WindowLevel::Normal });
    };
    apply(&mut pet, &set);
    pet.check_clock(&mut rig, local_hour());
    pet.check_period(&mut rig, local_hour());
    let o = rig.outfit;
    let start_setup = |pet: &mut pet::Pet, rig: &mut rig::Rig, set: &lilith_core::settings::Settings| {
        pet.start_setup(rig, &super::rip_dir(), desk_count(), &super::user_name(), set.get("profile").filter(|p| !p.is_null()));
    };
    if set.get("profile").and_then(lilith_core::profile::clean).is_none() { start_setup(&mut pet, &mut rig, &set); }
    else { pet.play(&mut rig, o.greet); pet.greet(&mut rig); }
    let mut clock_t = Instant::now();
    let mut sys_t = Instant::now();
    struct TuckAnim { on: bool, t: f64, to: R, right: bool, moved: bool }
    let mut tuck_anim: Option<TuckAnim> = None;
    let mut want_tuck: Option<(bool, bool)> = None;
    let mut pending_tuck: Option<bool> = None;
    let mut tuck_return: Option<(i32, i32)> = None;
    let (mut auto_tucked, mut full_dismissed, mut fg_full) = (false, false, false);
    let mut alpha = 1f32;
    while !s.quit.load(SeqCst) {
        if s.reload.load(SeqCst) { day.save(); return Ok(true); }
        let g = crate::menu::GEN.load(SeqCst);
        if g != gen {
            gen = g;
            set = crate::menu::get();
            let l = crate::menu::str_of(&set, "lang");
            if l != lang {
                lang = l;
                pet.talk = crate::talk::Talk::load(&rip, data_dir.as_deref(), &lang, seed ^ g as u64);
                log(&format!("dialogue: {} lines ({lang})", pet.talk.lines.by_id.len()));
                history.clear();
            }
            persona = persona_of(&pet.talk, &set);
            apply(&mut pet, &set);
            if !crate::menu::flag(&set, "hideFullscreen") && auto_tucked { auto_tucked = false; want_tuck = Some((false, true)); }
            if !crate::menu::flag(&set, "appAware") { fg_kind = None; if fg_private { fg_private = false; pet.on_private(&mut rig, false); } }
        }
        s.pajamas.store(rig.outfit.name == "pajamas", SeqCst);
        let now = Instant::now();
        let dt = (now - last).as_secs_f64();
        last = now;
        worst = worst.max(dt);

        let pos = (s.win_x.load(SeqCst), s.win_y.load(SeqCst));
        dpi = mon_at(pos.0, pos.1, w, h).scale;
        let (zoom, cx, cy) = rig.camera(w as f64, h as f64);
        let view = pet::View { x: pos.0, y: pos.1, w: w as f64, h: h as f64, zoom, cx, cy, dpi };
        let cur = os::cursor();

        if sys_t.elapsed().as_secs() >= 15 {
            sys_t = Instant::now();
            let idle = os::idle_secs();
            pet.sys_idle(&mut rig, idle);
            let app = last_fg.as_ref().map(|f| f.exe.clone()).filter(|e| !e.is_empty());
            for e in day.tick(lilith_core::day::Tick { app: app.as_deref(), kind: fg_kind, idle }) { if crate::menu::flag(&set, "appAware") { pet.day_event(e); } }
            if day_save_t.elapsed().as_secs() >= 60 { day_save_t = Instant::now(); day.save(); }
        }
        if clock_t.elapsed().as_secs() >= 30 { clock_t = Instant::now(); pet.check_clock(&mut rig, local_hour()); pet.check_period(&mut rig, local_hour()); pet.pillow_expired(&mut rig); }

        // the chat box: menu Talk / Ctrl+Alt+L / Ctrl+Alt+K (she comes out if tucked, says "Lilith~?")
        if let Some(initial) = s.chat_open.lock().unwrap().take() {
            s.input.lock().unwrap().push(pet::Input::Sys("chat-open"));
            if !card_open { form = Some(Form::new(FormKind::Chat, &initial)); os::focusable(&s.window, true); }
        }
        // the window's own events: the bar, the chat box and cards take theirs; the rest is hers
        let mut inputs: Vec<pet::Input> = vec![];
        for e in std::mem::take(&mut *s.ev.lock().unwrap()) {
            let local = |x: i32, y: i32| ((x - s.win_x.load(SeqCst)) as f32, (y - s.win_y.load(SeqCst)) as f32);
            match e {
                Ev::Down(x, y) => {
                    pressed = true;
                    let (lx, ly) = local(x, y);
                    if let Some(f) = form.as_mut().filter(|f| inside(&f.hit.rect, lx, ly)) {
                        f.typed = Instant::now();
                        if let Some(a) = form_click(f, lx, ly) {
                            if f.chat() { s.chat_in.lock().unwrap().push(a); f.text.clear(); } else { s.input.lock().unwrap().push(pet::Input::Card(a)); form = None; card_open = false; os::focusable(&s.window, false); }
                        }
                        skip_up = true;
                        continue;
                    }
                    if let Some((r, buttons)) = &bar {
                        if inside(r, lx, ly) {
                            if let Some(i) = buttons.iter().position(|b| inside(b, lx, ly)) {
                                let a = ui::BAR_ACTIONS[i];
                                if let Some(m) = a.strip_prefix("music-") { super::music(match m { "prev" => "prev", "next" => "next", _ => "toggle" }); } else { bar_open = false; super::launch(a); }
                            }
                            skip_up = true;
                            continue;
                        }
                        bar_open = false;   // a click elsewhere closes it
                    }
                    inputs.push(pet::Input::Down(x, y));
                }
                Ev::Up => { pressed = false; inputs.push(pet::Input::Up); }
                Ev::Right => {   // pet.js contextmenu: the bar above her head (the tray keeps the full menu)
                    if pet.tucked { want_tuck = Some((false, false)); } else { bar_open = !bar_open; }
                }
                Ev::Move => away_t = Instant::now(),
                Ev::Wheel(n, ctrl) => {
                    let on_bubble = bubble_hit.as_ref().is_some_and(|b| b.max_scroll > 0.0 && { let (lx, ly) = local(cur.0, cur.1); inside(&b.rect, lx, ly) });
                    if on_bubble { if let Some(b) = &bubble_hit { chip_scroll = (chip_scroll - n as f32 * b.row).clamp(0.0, b.max_scroll); } }
                    else if !s.tucked.load(SeqCst) { let (l, f) = wheel(s, n, ctrl); pill = Some((l, f, Instant::now())); }
                }
                Ev::Text(t) => if let Some(f) = form.as_mut() { f.typed(&t) },
                Ev::Key(k) => {
                    if k == Key::Esc { bar_open = false; }
                    let Some(f) = form.as_mut() else { continue };
                    f.typed = Instant::now();
                    match k {
                        Key::Back => { f.text.pop(); }
                        Key::Esc => { if !f.chat() { s.input.lock().unwrap().push(pet::Input::Card("cancel".into())); card_open = false; } form = None; os::focusable(&s.window, false); }
                        Key::Enter => if let Some(a) = f.ok() {
                            if f.chat() { s.chat_in.lock().unwrap().push(a); f.text.clear(); } else { s.input.lock().unwrap().push(pet::Input::Card(a)); form = None; card_open = false; os::focusable(&s.window, false); }
                        },
                        Key::Up | Key::Down => { let d = if k == Key::Up { 1 } else { -1 }; f.day = ((f.day as i32 - 1 + d).rem_euclid(31) + 1) as u32; }
                        Key::Tab => {}
                    }
                }
            }
        }
        if form.as_ref().is_some_and(|f| f.chat() && f.typed.elapsed().as_secs_f64() >= CHAT_IDLE) { form = None; os::focusable(&s.window, false); }
        if bar_open && away_t.elapsed().as_secs() >= 4 && !hover { bar_open = false; }   // no focus to lose here: it closes once you've moved off her
        inputs.extend(std::mem::take(&mut *s.input.lock().unwrap()));
        for ev in inputs {
            if let (pet::Input::Card(a), Some((id, tool, input, _))) = (&ev, &asking) {   // the permission card answered
                let d = if a == "allow" || a == "session" { lilith_cc::Decision::Allow } else { lilith_cc::Decision::Deny };
                if a == "session" { session_ok.insert(tool.clone()); }
                log(&format!("drive: permission {} ({a})", if d == lilith_cc::Decision::Allow { "allowed" } else { "denied" }));
                panel_add(&format!("[{tool} {}]\n", if a == "session" { "allowed for this session" } else if d == lilith_cc::Decision::Allow { "allowed" } else { "denied" }));
                if let Some(dr) = drive.as_mut() { dr.answer(id, d, input); }
                asking = None;
                pet.talk.dismiss();
                continue;
            }
            if let (pet::Input::Down(x, y), Some(b)) = (&ev, &bubble_hit) {
                let (lx, ly) = ((x - s.win_x.load(SeqCst)) as f32, (y - s.win_y.load(SeqCst)) as f32);
                if inside(&b.rect, lx, ly) {
                    let chip = b.chips.iter().position(|r| inside(r, lx, ly));
                    if let Some(a) = pet.bubble_click(&mut rig, chip) { super::bubble_action(&a); }
                    skip_up = true;
                    continue;
                }
            }
            if matches!(ev, pet::Input::Up) && std::mem::take(&mut skip_up) { continue; }
            if matches!(ev, pet::Input::Sys("tuck")) { want_tuck = Some((!pet.tucked, false)); continue; }
            if let pet::Input::Sys(k) = ev { if let Some(kind) = k.strip_prefix("demo-") { if kind == "stop" { pet.demo_stop(&mut rig) } else { pet.demo_start(&mut rig, kind) } continue; } }
            if pet.demo_on() && matches!(ev, pet::Input::Down(..)) { pet.demo_stop(&mut rig); continue; }
            if matches!(ev, pet::Input::Sys("setup")) { if pet.tucked { want_tuck = Some((false, false)); } else { start_setup(&mut pet, &mut rig, &set); } continue; }
            if matches!(ev, pet::Input::Sys("chat-open")) { if pet.tucked { want_tuck = Some((false, false)); } else { pet.call_lilith(&mut rig); } continue; }
            if pet.tucked || tuck_anim.is_some() {
                if matches!(ev, pet::Input::Down(..)) && tuck_anim.is_none() { want_tuck = Some((false, false)); }
                if matches!(ev, pet::Input::Down(..) | pet::Input::Up) { continue; }
            }
            let was = pet.dragging;
            pet.input(&mut rig, &view, ev);
            if was && !pet.dragging {
                s.dragging.store(false, SeqCst);
                drop_now = true;
            }
        }
        if std::mem::take(&mut pet.drop_req) && !pet.tucked && tuck_anim.is_none() && rig.frame.is_none() && fall.is_none() && !s.dragging.load(SeqCst) {
            let wa = work_area(s, w, h);
            let y = (s.win_y.load(SeqCst) - (wa.bottom - wa.top) * 35 / 100).max(wa.top);
            os::place(&s.window, s.win_x.load(SeqCst), y, None);
            s.win_y.store(y, SeqCst);
            perch = None;
            if rig.has(rig.outfit.falling) { rig.ctl.animation_state.set_empty_animation(rig::T_FACE, 0.1); let _ = rig.ctl.animation_state.set_animation_by_name(rig::T_BODY, rig.outfit.falling, true); }
            drop_at = Some(Instant::now() + std::time::Duration::from_millis(350));
        }
        if drop_at.is_some_and(|t| Instant::now() >= t) { drop_at = None; drop_now = true; }
        if drop_now && matches!(pet.activity, Some(pet::Activity::Sit | pet::Activity::Lie | pet::Activity::Standing)) { pet.end_activity(&mut rig); pet.idle(&mut rig); }
        if let Some(units) = pet.sit_req.take() {
            let wa = work_area(s, w, h);
            let lying = pet.activity == Some(pet::Activity::Lie);
            let ledge = perch.and_then(|(id, _)| wins.iter().find(|r| r.id == id)).map(|r| r.y as i32)
                .or_else(|| (lying && fall.is_none() && !s.dragging.load(SeqCst)).then_some(wa.bottom));
            let (x, y) = (s.win_x.load(SeqCst), s.win_y.load(SeqCst));
            let px = (units as f64 / zoom).round() as i32;
            let ok = px > 0 && ledge.is_some();
            let (npx, nup) = if ok { (px, if perch.is_some() { px + (normal_h as f64 * SIT_HEADROOM) as i32 } else { 0 }) } else { (0, 0) };
            if (npx, nup) != (sit_px, sit_up) {
                let top = ledge.map_or(y + sit_up - sit_px, |l| l - normal_h as i32) + npx - nup;
                h = normal_h + nup as u32;
                os::place(&s.window, x, top, Some((w, h)));
                s.win_y.store(top, SeqCst);
                prev_pos = (x, top);
                gfx.resize(w, h)?;
                hit_on = None;
                (sit_px, sit_up) = (npx, nup);
                if s.dragging.load(SeqCst) { s.grab_x.store(s.grab_x.load(SeqCst).min(w as i32 / 2), SeqCst); s.grab_y.store(h as i32 / 3, SeqCst); } else { poof = 0.0; burst_req = true; }
                log(&format!("seat {npx} px below the ledge, headroom {nup} px"));
            }
            rig.seat_shift = if ok { units } else { 0.0 };
            rig.head_up = sit_up as f64;
            if units > 0.0 { pet.sit_moved(&mut rig, ok); }
        }
        if drop_now {
            drop_now = false;
            perch = None;
            let wa = work_area(s, w, h);
            let x = lilith_core::settings::clamp_x(s.win_x.load(SeqCst) as f64, w as f64, &lilith_core::settings::Rect { x: wa.left as f64, y: wa.top as f64, width: (wa.right - wa.left) as f64, height: (wa.bottom - wa.top) as f64 }) as i32;
            let y = s.win_y.load(SeqCst);
            let (top, id) = lilith_core::settings::landing(&wins, x as f64 + w as f64 / 2.0, (y + h as i32) as f64, wa.bottom as f64);
            let floor = top as i32 - h as i32;
            let in_air = y < floor - 2;
            pet.fall_start(&mut rig, in_air, !in_air && id.is_some());
            if in_air { fall = Some((motion::Fall::new(y as f64, floor as f64, (wa.bottom - wa.top) as f64), x, id)); }
            else {
                if (x, y) != (s.win_x.load(SeqCst), floor) {
                    os::place(&s.window, x, floor, None);
                    s.win_x.store(x, SeqCst);
                    s.win_y.store(floor, SeqCst);
                }
                perch = id.and_then(|id| wins.iter().find(|r| r.id == id)).map(|r| (r.id, x - r.x as i32));
            }
        }
        for (t, a) in std::mem::take(&mut *s.say.lock().unwrap()) { match a { Some(a) => pet.talk.show_action(&t, 0.0, &a), None => pet.talk.show_default(&t) } }
        let now_song = s.music.lock().unwrap().clone();
        if now_song != last_song { super::ui::PLAYING.store(now_song.as_ref().is_some_and(|m| m.playing), std::sync::atomic::Ordering::SeqCst); log(&format!("spotify {}", now_song.as_ref().map_or("none", |m| if m.playing { "playing" } else { "paused" }))); last_song = now_song; if tuck_anim.is_none() { pet.on_music(&mut rig, last_song.as_ref()); } }
        let typed: Vec<String> = std::mem::take(&mut *s.chat_in.lock().unwrap());
        if s.stop_drive.swap(false, SeqCst) { if let Some(mut d) = drive.take() { d.kill(); log("drive: stopped from the menu"); pet.chat_error(&mut rig, "Claude stopped."); } }
        for text in typed {
            pet.chat_sent(&mut rig);
            let wd = text.trim().trim_end_matches(['.', '!']).to_lowercase();
            let wd = wd.strip_suffix(" song").or_else(|| wd.strip_suffix(" track")).unwrap_or(&wd);
            if let Some(a) = match wd { "next" | "skip" => Some("next"), "previous" | "prev" | "back" => Some("prev"), "pause" | "play" | "resume" => Some("toggle"), _ => None } { super::music(a); continue; }
            if let Some(cc) = text.strip_prefix("/cc ").or_else(|| text.strip_prefix("/claude ")).map(str::trim).filter(|t| !t.is_empty()) {
                if drive.is_none() {
                    let dir = super::cc_dir(&set);
                    let resume = set.get("ccSessions").and_then(|m| m.get(dir.to_string_lossy().as_ref())).and_then(|v| v.as_str()).map(str::to_owned);
                    match crate::drive::Drive::start(&dir, resume, lilith_core::receiver::port_from_env(), drive_tx.clone()) {
                        Ok(d) => { log(&format!("drive: claude started in {}", dir.display())); panel_add(&format!("\n=== Claude in {} ===\n", dir.display())); session_ok.clear(); drive = Some(d); }
                        Err(e) => { log(&format!("drive: {e}")); pet.chat_error(&mut rig, &e); }
                    }
                }
                if let Some(d) = drive.as_mut() { panel_add(&format!("\n> {cc}\n")); if let Err(e) = d.send(cc) { log(&format!("drive send: {e}")); } }
                continue;
            }
            let open = drive.is_some() || last_hook.is_some_and(|t| t.elapsed().as_secs() < 1800) || os::claude_open();
            if chat_mode != Some(open) { history.clear(); chat_mode = Some(open); }
            let mode = if open { lilith_core::prompts::CLAUDE_OPEN } else { lilith_core::prompts::CLAUDE_CLOSED };
            let mut msgs = vec![serde_json::json!({ "role": "system", "content": format!("{persona}\n\n{mode}") })];
            msgs.extend(history.iter().cloned());
            msgs.push(serde_json::json!({ "role": "user", "content": text }));
            chat_turn += 1;
            chat_user = text;
            crate::chat::spawn(chat_turn, msgs, model.clone(), lang.clone(), chat_tx.clone());
        }
        while let Ok((turn, ev)) = chat_rx.try_recv() {
            if turn != chat_turn { continue; }
            match ev {
                crate::chat::ChatEv::Start => pet.chat_start(&mut rig),
                crate::chat::ChatEv::Token(t) => pet.chat_token(&t),
                crate::chat::ChatEv::End(_) if turn == narrate_turn => {
                    pet.chat_end(&mut rig);
                    log(&format!("claude: narrated ({} chars)", pet.talk.shown_text().map_or(0, |b| b.chars().count())));
                    if let Some(t) = pet.talk.shown_text().map(str::to_owned) { let more = lilith_life::i18n::t(&lang, "claude.clickReply", &[]); pet.talk.show_action(&format!("{t}\n{more}"), 15_000.0, "reply"); }
                }
                crate::chat::ChatEv::Error(ref e, _) if turn == narrate_turn => { log(&format!("claude: narration failed: {e}")); let t = lilith_life::i18n::t(&lang, "claude.finished", &[]); pet.talk.show_action(&t, 15_000.0, "reply"); }
                crate::chat::ChatEv::End(full) => {
                    pet.chat_end(&mut rig);
                    history.push(serde_json::json!({ "role": "user", "content": std::mem::take(&mut chat_user) }));
                    history.push(serde_json::json!({ "role": "assistant", "content": full }));
                    let n = history.len(); if n > 20 { history.drain(..n - 20); }
                }
                crate::chat::ChatEv::Error(m, a) => { pet.chat_error(&mut rig, &m); if let Some(a) = a { pet.talk.show_action(&m, 0.0, &a); } }
            }
        }
        while let Ok(ev) = drive_rx.try_recv() {
            use lilith_cc::Event as E;
            match ev {
                crate::drive::DriveEv::Cc(E::SystemInit { session_id, model, .. }) => {
                    log(&format!("drive: session {session_id} {}", model.unwrap_or_default()));
                    if let Some(d) = &drive { crate::menu::remember_session(&d.dir.to_string_lossy(), &session_id); }
                }
                crate::drive::DriveEv::Cc(E::AssistantDelta { text }) => { panel_add(&text); drive_text.push_str(&text); }
                crate::drive::DriveEv::Cc(E::ToolUse { name, input, .. }) => {
                    panel_add(&format!("\n[{name}] {}\n", crate::drive::what(&input)));
                    turn_log.tool(&name, &input);
                    last_hook = Some(Instant::now());
                    pet.on_claude(&mut rig, &serde_json::json!({ "hook_event_name": "PreToolUse", "tool_name": name, "tool_input": input }));
                }
                crate::drive::DriveEv::Cc(E::ToolResult { is_error: true, .. }) => { panel_add("[tool error]\n"); turn_log.errors += 1; pet.claude_worried(&mut rig) }
                crate::drive::DriveEv::Cc(E::PermissionRequest { request_id, tool_name, input }) => {
                    log(&format!("drive: permission asked for {tool_name}"));
                    panel_add(&format!("\n[permission?] {tool_name}: {}\n", crate::drive::what(&input)));
                    if tool_name.starts_with("mcp__lilith__") || (tool_name != "Bash" && session_ok.contains(&tool_name)) {
                        if let Some(d) = drive.as_mut() { d.answer(&request_id, lilith_cc::Decision::Allow, &input); }
                        panel_add("[allowed for this session]\n");
                    } else { asks.push_back((request_id, tool_name, input)); }
                }
                crate::drive::DriveEv::Cc(E::Result { is_error, cost_usd, duration_ms, .. }) => {
                    panel_add(&format!("\n--- {} ${} {:.1} s ---\n", if is_error { "error" } else { "done" }, cost_usd.map_or("?".into(), |c| format!("{c:.4}")), duration_ms.unwrap_or(0) as f64 / 1000.0));
                    log(&format!("drive: result error={is_error} cost_usd={} ms={}", cost_usd.map_or("?".into(), |c| format!("{c:.4}")), duration_ms.unwrap_or(0)));
                    pet.claude_reply = std::mem::take(&mut drive_text);
                    let facts = std::mem::take(&mut turn_log).summary(is_error, cost_usd, duration_ms.unwrap_or(0) as f64 / 1000.0);
                    chat_turn += 1;
                    narrate_turn = chat_turn;
                    let msgs = vec![serde_json::json!({ "role": "system", "content": format!("{persona}\n\n{}", lilith_core::prompts::CLAUDE_NARRATE) }), serde_json::json!({ "role": "user", "content": facts })];
                    crate::chat::spawn(chat_turn, msgs, model.clone(), lang.clone(), chat_tx.clone());
                }
                crate::drive::DriveEv::Cc(_) => {}
                crate::drive::DriveEv::Exited => { log("drive: claude exited"); panel_add("\n=== Claude exited ===\n"); drive = None; turn_log = Default::default(); drive_text.clear(); }
            }
        }
        if let Some((id, tool, input, t)) = &asking {
            let gone = drive.is_none();
            if gone || t.elapsed().as_secs() >= 120 {
                log(&format!("drive: permission {}", if gone { "dropped (Claude exited)" } else { "denied (timed out)" }));
                if let Some(d) = drive.as_mut() { d.answer(id, lilith_cc::Decision::Deny, input); panel_add(&format!("[{tool} denied: no answer in 2 min]\n")); }
                asking = None;
                pet.talk.dismiss();
                if card_open { form = None; card_open = false; os::focusable(&s.window, false); }
            }
        }
        if drive.is_none() { asks.clear(); }
        if asking.is_none() { if let Some((id, tool, input)) = asks.pop_front() {
            if pet.tucked { want_tuck = Some((false, false)); }
            pet.talk.show(&crate::drive::ask_text(&tool, &input), 120_000.0);
            let mut b = vec![("Allow".to_owned(), "allow".to_owned()), ("Deny".to_owned(), "deny".to_owned())];
            if tool != "Bash" { b.push(("Allow for this session".to_owned(), "session".to_owned())); }
            form = Some(Form::new(FormKind::Card(pet::opening::CardReq { card: pet::opening::Card::Buttons(b), error: format!("Claude wants to use {tool}"), ok: String::new(), skip: String::new() }), ""));
            card_open = true;
            os::focusable(&s.window, true);
            asking = Some((id, tool, input, Instant::now()));
        } }
        s.driving.store(drive.is_some(), SeqCst);
        while let Some(evt) = s.hooks.lock().unwrap().try_recv().ok() {
            if evt["hook_event_name"] == "LilithMcp" { log(&format!("mcp {}", evt["tool"].as_str().unwrap_or(""))); if tuck_anim.is_none() { pet.on_mcp(&mut rig, &evt); } continue; }
            last_hook = Some(Instant::now());
            log(&format!("claude {} {}{}", evt["hook_event_name"].as_str().unwrap_or(""), evt["tool_name"].as_str().unwrap_or(""), if pet.tucked { " (tucked, ignored)" } else { "" }));
            note_file(&s.files, &evt);
            if tuck_anim.is_none() { pet.on_claude(&mut rig, &evt); }
            let reply = evt["last_assistant_message"].as_str().unwrap_or("").trim();
            if evt["hook_event_name"] == "Stop" && !reply.is_empty() && !pet.tucked && !pet.demo_on() {
                pet.claude_reply = reply.to_owned();
                let profile = set.get("profile").and_then(lilith_core::profile::clean);
                let user = profile.map_or_else(|| { let u = super::user_name(); if u.is_empty() { "you".into() } else { u } }, |p| p.name);
                let ask = format!("Claude just finished a task and said this:\n\"\"\"{}\"\"\"\nTell {user} in one short sentence, in your voice, what Claude did.", reply.chars().take(2500).collect::<String>());
                chat_turn += 1;
                narrate_turn = chat_turn;
                let msgs = vec![serde_json::json!({ "role": "system", "content": format!("{persona}\n\n{}", lilith_core::prompts::CLAUDE_OPEN) }), serde_json::json!({ "role": "user", "content": ask })];
                crate::chat::spawn(chat_turn, msgs, model.clone(), lang.clone(), chat_tx.clone());
            }
        }
        pet.bar_open = bar_open;
        if let pet::Act::StartDrag { grab } = pet.tick(&mut rig, &view, cur, dt) {
            if fall.take().is_some() { pet.caught(); }
            s.grab_x.store(grab.0, SeqCst);
            s.grab_y.store(grab.1, SeqCst);
            s.dragging.store(true, SeqCst);
        }
        if let Some(c) = pet.card.take() { pet.card_close = false; form = Some(Form::new(FormKind::Card(c), "")); card_open = true; os::focusable(&s.window, true); }
        if std::mem::take(&mut pet.card_close) && card_open { form = None; card_open = false; os::focusable(&s.window, false); }
        if desk_check.is_some_and(|t| t.elapsed().as_secs() >= 15) && !pet.setup_on() { desk_check = None; if set.get("profile").is_some_and(|p| !p.is_null()) { if let Some(n) = desk_count() { pet.desk_changed(&rip, n); } } }
        if let Some(l) = pet.lang_out.take() { crate::menu::set_value("lang", l.into()); }
        if let Some(p) = pet.profile_out.take() { crate::menu::set_value("profile", p); log("profile saved"); }
        // resize: stand up first, wait out drags, falls, tucks
        if s.size_req.swap(false, SeqCst) { size_want = true; }
        if size_want && !pet.tucked && tuck_anim.is_none() && !s.dragging.load(SeqCst) && fall.is_none() {
            let seated = matches!(pet.activity, Some(pet::Activity::Chair | pet::Activity::Sleep | pet::Activity::Waking | pet::Activity::Sit | pet::Activity::Lie));
            if rig.frame.is_some() || sit_px != 0 || sit_up != 0 || seated { pet.end_activity(&mut rig); }
            else if !pet.frame_dirty && pet.sit_req.is_none() {
                size_want = false;
                let (b, _, _) = super::initial_bounds(&super::monitors_cached(), &set);
                let (tw, th) = ((b.right - b.left) as u32, (b.bottom - b.top) as u32);
                let (hv, v) = grow.map_or((h as f64, 0.0), |g| (g.0, g.1));
                let (ww, wh) = (w.max(tw), h.max(th));
                if (ww, wh) != (w, h) {
                    let (x, y) = (s.win_x.load(SeqCst) + w as i32 / 2 - ww as i32 / 2, s.win_y.load(SeqCst) + h as i32 - wh as i32);
                    move_at_present = Some((x, y, ww as i32, wh as i32));
                    s.win_x.store(x, SeqCst);
                    s.win_y.store(y, SeqCst);
                    prev_pos = (x, y);
                    (w, h) = (ww, wh);
                    gfx.resize(w, h)?;
                }
                grow = Some((hv, v, tw, th));
                size_from.get_or_insert(h);
                rig.vis = hv / h as f64;
                let want_tex = rig::texture_scale(th as f64, QUALITY.load(SeqCst));
                if want_tex != scale_tex {
                    scale_tex = want_tex;
                    let (k, job) = rig.page_job(want_tex);
                    let (tx, rx) = std::sync::mpsc::channel();
                    tex_rx = Some(rx);
                    std::thread::spawn(move || for (i, path) in job {
                        let Ok(mut p) = rig::decode_scaled(&path, k) else { continue };
                        if let Some(px) = p.rgba.take() { p.bc3 = Some(rig::to_bc3(&px, p.w, p.h)); }
                        if tx.send((k, i, p)).is_err() { return; }
                    });
                }
                log(&format!("size -> {tw}x{th} (window {w}x{h}, textures {}%)", scale_tex * 100.0));
            }
        }
        if let Some(rx) = &tex_rx {
            let mut done = false;
            for _ in 0..3 { match rx.try_recv() { Ok((k, i, p)) => rig.swap_page(k, i, p), Err(std::sync::mpsc::TryRecvError::Empty) => break, Err(_) => { done = true; break; } } }
            upload(&mut gfx, &mut rig)?;
            if done { tex_rx = None; }
        }
        if grow.is_some() && (rig.frame.is_some() || sit_px != 0 || sit_up != 0 || tuck_anim.is_some() || s.dragging.load(SeqCst) || fall.is_some()) {
            (grow, rig.vis, size_want) = (None, 1.0, true);
        }
        if let Some((hv, v, tw, th)) = grow.as_mut() {
            let (om, dts) = (16.0, dt.min(1.0 / 30.0));
            *v += (om * om * (*th as f64 - *hv) - 2.0 * om * *v) * dts;
            *hv += *v * dts;
            rig.vis = *hv / h as f64;
            if (*th as f64 - *hv).abs() < 0.5 && v.abs() < 2.0 {
                let (tw, th) = (*tw, *th);
                let (x, y) = (s.win_x.load(SeqCst) + w as i32 / 2 - tw as i32 / 2, s.win_y.load(SeqCst) + h as i32 - th as i32);
                move_at_present = Some((x, y, tw as i32, th as i32));
                s.win_x.store(x, SeqCst);
                s.win_y.store(y, SeqCst);
                prev_pos = (x, y);
                (w, h, normal_w, normal_h) = (tw, th, tw, th);
                gfx.resize(w, h)?;
                rig.vis = 1.0;
                grow = None;
                log(&format!("size settled {tw}x{th} at {x},{y}"));
                if let Some(from) = size_from.take().filter(|&f| f != th) {
                    let frac = set.get("sizeFrac").and_then(serde_json::Value::as_f64).unwrap_or(0.0);
                    let max = frac >= lilith_core::settings::SIZE_MAX - 1e-3 || (frac == 0.0 && crate::menu::str_of(&set, "size") == "large");
                    pet.size_said(&mut rig, if th < from { "Shrink" } else if max { "MaxSize" } else { "Grow" });
                }
            }
        }
        if std::mem::take(&mut pet.frame_dirty) && tuck_anim.is_none() {
            reframe(s, &rig, &mut gfx, (&mut w, &mut h), &mut normal_rect, (normal_w, normal_h))?;
            hit_on = None;
            perch = None;
            prev_pos = (s.win_x.load(SeqCst), s.win_y.load(SeqCst));
            if s.dragging.load(SeqCst) { s.grab_x.store(w as i32 / 2, SeqCst); s.grab_y.store(h as i32 / 3, SeqCst); }
            else { poof = 0.0; burst_req = true; }
        }
        poof += dt;
        if tuck_anim.is_none() { alpha = ((poof - POOF_HIDE) / POOF_FADE).clamp(0.0, 1.0) as f32; }
        let step = std::mem::take(&mut pet.walk_step);
        if step != 0 {
            if perch.is_some() || fall.is_some() || s.dragging.load(SeqCst) || tuck_anim.is_some() { pet.stop_walk(&mut rig); }
            else {
                let (x, y) = (s.win_x.load(SeqCst), s.win_y.load(SeqCst));
                let wa = work_area(s, w, h);
                let nx = (x + step).clamp(wa.left, (wa.right - w as i32).max(wa.left));
                if nx != x {
                    os::place(&s.window, nx, y, None);
                    s.win_x.store(nx, SeqCst);
                    prev_pos.0 = nx;
                }
                if nx == wa.left || nx == wa.right - w as i32 { pet.stop_walk(&mut rig); }
            }
        }
        pet.perched = perch.is_some();
        if let Some((f, x, id)) = fall.as_mut() {
            let landed = f.step(dt);
            let y = f.y.round() as i32;
            os::place(&s.window, *x, y, None);
            s.win_x.store(*x, SeqCst);
            s.win_y.store(y, SeqCst);
            if landed {
                let (x, id) = (*x, *id);
                fall = None;
                perch = id.and_then(|id| wins.iter().find(|r| r.id == id)).map(|r| (r.id, x - r.x as i32));
                pet.landed(&mut rig, perch.is_some());
            }
        }

        if let Some(on) = pet.tuck_req.take() { want_tuck = Some((on, false)); }
        if act_tuck_at.is_some_and(|t: Instant| t.elapsed().as_secs() >= 4) { act_tuck_at = None; want_tuck = Some((!pet.tucked, false)); }
        if let Some((on, auto)) = want_tuck.take() {
            if !auto && !on && auto_tucked { auto_tucked = false; full_dismissed = true; }
            if auto && on && pet.setup_on() {}
            else if tuck_anim.is_some() { pending_tuck = Some(on); }
            else if on != pet.tucked && !s.dragging.load(SeqCst) && fall.is_none() {
                let (x, y) = (s.win_x.load(SeqCst), s.win_y.load(SeqCst));
                let (to, right) = if on {
                    tuck_return = Some((x, y));
                    tuck_rect(x + w as i32 / 2, y + h as i32 / 2, normal_h as i32)
                } else {
                    let (rx, ry) = tuck_return.unwrap_or((x, y));
                    (untuck_rect(rx, ry, normal_w as i32, normal_h as i32), false)
                };
                if on && auto { auto_tucked = true; }
                perch = None;
                bar_open = false;
                pet.tuck_start(&mut rig, on);
                if std::mem::take(&mut pet.frame_dirty) { rig.frame = None; normal_rect = None; }
                if pet.sit_req.take().is_some() { rig.seat_shift = 0.0; rig.head_up = 0.0; (sit_px, sit_up) = (0, 0); }
                s.tucked.store(on, SeqCst);
                tuck_anim = Some(TuckAnim { on, t: 0.0, to, right, moved: false });
                burst_req = true;
            }
        }
        if let Some(a) = tuck_anim.as_mut() {
            a.t += dt;
            if !a.moved && a.t >= TUCK_MOVE {
                a.moved = true;
                let r = a.to;
                os::place(&s.window, r.left, r.top, Some(((r.right - r.left) as u32, (r.bottom - r.top) as u32)));
                s.win_x.store(r.left, SeqCst);
                s.win_y.store(r.top, SeqCst);
                prev_pos = (r.left, r.top);
                w = (r.right - r.left) as u32;
                h = (r.bottom - r.top) as u32;
                gfx.resize(w, h)?;
                hit_on = None;
                pet.tuck_done(&mut rig, a.on, a.right);
                sparks.clear();
                burst_req = true;
            }
            alpha = if a.moved { ((a.t - TUCK_MOVE) / TUCK_FADE).min(1.0) as f32 } else { (1.0 - a.t / TUCK_FADE).max(0.0) as f32 };
            if a.moved && a.t >= TUCK_MOVE + TUCK_FADE {
                tuck_anim = None;
                alpha = 1.0;
                if let Some(p) = pending_tuck.take() { want_tuck = Some((p, true)); }
            }
        }

        if desk_t.elapsed().as_millis() >= 150 {
            desk_t = Instant::now();
            wins = desk.lock().map(|g| g.0.clone()).unwrap_or_default();
            if let Some((id, dx)) = perch {
                if s.dragging.load(SeqCst) || fall.is_some() { perch = None; }
                else {
                    match wins.iter().find(|r| r.id == id) {
                        Some(r) if !r.max => {
                            let (nx, ny) = (r.x as i32 + dx, r.y as i32 + sit_px - h as i32);
                            if (nx, ny) != (s.win_x.load(SeqCst), s.win_y.load(SeqCst)) {
                                os::place(&s.window, nx, ny, None);
                                s.win_x.store(nx, SeqCst);
                                s.win_y.store(ny, SeqCst);
                            }
                        }
                        _ => { perch = None; drop_now = true; }
                    }
                }
            }
        }
        if fg_t.elapsed().as_millis() >= 1000 {
            fg_t = Instant::now();
            let fg = desk.lock().ok().and_then(|g| g.1.clone());
            if fg != last_fg {
                let (exe, title) = fg.as_ref().map_or(("", ""), |f| (f.exe.as_str(), f.title.as_str()));
                let snipping = ["gnome-screenshot", "spectacle", "flameshot", "screencaptureui", "Screenshot"].iter().any(|n| n.eq_ignore_ascii_case(exe));
                if !snipping {
                    let aware = crate::menu::flag(&set, "appAware");
                    let private = aware && lilith_core::apps::is_private(exe, title);
                    if private != fg_private { fg_private = private; pet.on_private(&mut rig, private); }
                    let kind = if aware { lilith_core::apps::app_kind(exe, title) } else { None };
                    if kind != fg_kind { fg_kind = kind; fg_since = Instant::now(); fg_told = false; }
                    if let Some(f) = &fg {
                        if f.full != fg_full {
                            fg_full = f.full;
                            if f.full { if !pet.tucked && !full_dismissed && crate::menu::flag(&set, "hideFullscreen") { want_tuck = Some((true, true)); } }
                            else { full_dismissed = false; if auto_tucked { auto_tucked = false; want_tuck = Some((false, true)); } }
                        }
                    }
                    last_fg = fg;
                }
            }
            if let Some(k) = fg_kind {
                if !fg_told && fg_since.elapsed().as_secs() >= 8 {
                    fg_told = true;
                    if fg_said.get(k).is_none_or(|t: &Instant| t.elapsed().as_secs() >= 1800) { fg_said.insert(k, Instant::now()); pet.on_app(&mut rig, k); }
                }
            }
        }

        // drag: follow the cursor once per frame, right before this frame is drawn
        if s.dragging.load(SeqCst) {
            let p = os::cursor();
            let (x, y) = motion::drag_pos(p, (s.grab_x.load(SeqCst), s.grab_y.load(SeqCst)));
            if (x, y) != (s.win_x.load(SeqCst), s.win_y.load(SeqCst)) {
                os::place(&s.window, x, y, None);
                s.win_x.store(x, SeqCst);
                s.win_y.store(y, SeqCst);
            }
        }

        let (zoom, cx, cy) = rig.camera(w as f64, h as f64);
        let pos = (s.win_x.load(SeqCst), s.win_y.load(SeqCst));
        let (dx, dy) = motion::physics_delta(prev_pos, pos, dpi);
        prev_pos = pos;
        if dx != 0.0 || dy != 0.0 { rig.physics_translate(dx, dy, zoom); }
        rig.update(dt as f32);
        let rs = rig.renderables();

        // click-through outside her opaque pixels (and the bubble, bar and chat box / card)
        if !s.dragging.load(SeqCst) {
            let (lx, ly) = ((cur.0 - pos.0) as f64, (cur.1 - pos.1) as f64);
            let inside_win = lx >= 0.0 && ly >= 0.0 && lx < w as f64 && ly < h as f64;
            let (fx, fy) = (lx as f32, ly as f32);
            let on_ui = bubble_hit.as_ref().is_some_and(|b| inside(&b.rect, fx, fy)) || bar.as_ref().is_some_and(|b| inside(&b.0, fx, fy)) || form.as_ref().is_some_and(|f| inside(&f.hit.rect, fx, fy));
            let now_hover = inside_win && (on_ui || {
                let wx = cx + (lx - w as f64 / 2.0) * zoom;
                let wy = cy - (ly - h as f64 / 2.0) * zoom;
                rig::hit(&rs, &rig.pages, wx as f32, wy as f32)
            });
            if inside_win { away_t = Instant::now(); }
            hover = now_hover;
            if !pressed && hit_on != Some(hover) {
                hit_on = Some(hover);
                let _ = s.window.set_cursor_hittest(hover);
            }
        }

        gfx.draw(&rs, (zoom, cx, cy), alpha)?;
        ui.begin(w, h);
        if std::mem::take(&mut burst_req) {
            let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
            for v in rs.iter().flat_map(|r| r.vertices.iter()) { x0 = x0.min(v[0]); x1 = x1.max(v[0]); y0 = y0.min(v[1]); y1 = y1.max(v[1]); }
            if x0 <= x1 {
                let px = |x: f32, y: f32| (w as f64 / 2.0 + (x as f64 - cx) / zoom, h as f64 / 2.0 - (y as f64 - cy) / zoom);
                let (a, b) = (px(x0, y1), px(x1, y0));
                let (a, b) = ((a.0.min(b.0), a.1.min(b.1)), (a.0.max(b.0), a.1.max(b.1)));
                sparks.extend(crate::motion::burst(&mut || spark_rng.f(), (a.0, a.1, b.0, b.1), dpi));
                spark_t = 0.0;
            }
        }
        if !sparks.is_empty() {
            spark_t += dt.min(0.05);
            if spark_t > crate::motion::SPARK_LIFE { sparks.clear(); }
            let list: Vec<ui::Spark> = sparks.iter().filter_map(|k| k.at(spark_t).map(|(x, y, size, rot, opacity)| ui::Spark { x: x as f32, y: y as f32, size: size as f32, rot: rot as f32, opacity: opacity as f32, dot: k.dot })).collect();
            ui.sparks(&list);
        }
        let top = rs.iter().flat_map(|r| r.vertices.iter()).map(|v| v[1]).fold(f32::MIN, f32::max) as f64;
        let head = h as f64 / 2.0 - (top - cy) / zoom;
        // the bar and the pill: centred over her, bottom 10 px above her hair (win.rs above_head)
        let above = (head - 10.0 * dpi).max(40.0 * dpi) as f32;
        // stacked upwards from her hair, 6 px apart so nothing overlaps: bar, chat box, speech bubble, volume / size pill
        let gap = 6.0 * dpi as f32;
        let mut stack = above;
        bar = if bar_open && !pet.tucked { Some(ui.bar(w as f32 / 2.0, stack, dpi as f32, None)) } else { None };
        if let Some(b) = &bar { stack = b.0[1] - gap; }
        let chat_open = matches!(form.as_ref().map(|f| &f.kind), Some(FormKind::Chat));
        if let Some(f) = form.as_mut() { f.draw(&mut ui, w as f32, h as f32, dpi as f32, (t0.elapsed().as_millis() / 530) % 2 == 0, stack); }
        if chat_open { stack -= (34.0 * dpi as f32).round() + gap; }
        bubble_hit = None;
        if let Some((text, opacity)) = pet.talk.bubble() {
            let chips = pet.talk.chips();
            let key = chips.join("\n");
            if key != chip_key { chip_key = key; chip_scroll = 0.0; }
            let action = pet.talk.action().is_some();
            let hit = ui.bubble(&ui::Bubble { text, bottom: stack, opacity, dpi: dpi as f32, chips: &chips, action, scroll: chip_scroll });
            stack = hit.rect[1] - gap;
            bubble_hit = Some(hit);
        }
        if let Some((label, frac, t)) = &pill {
            let age = t.elapsed().as_secs_f32();
            if age > 1.4 { pill = None; } else { ui.pill(w as f32 / 2.0, stack, dpi as f32, label, *frac, (1.0 - (age - 1.2) / 0.2).clamp(0.0, 1.0)); }
        }
        if ui.used { gfx.overlay(ui.premultiplied(), w, h)?; }
        gfx.present()?;
        if let Some((x, y, ww, wh)) = move_at_present.take() {
            os::place(&s.window, x, y, Some((ww as u32, wh as u32)));
            hit_on = None;
        }
        // frame-rate cap (tray Settings > Frame rate), as win.rs: absolute deadlines, 2 ms early for the vsync wait
        let period = std::time::Duration::from_secs_f64(1.0 / crate::menu::FPS.load(SeqCst).max(1) as f64);
        let now = Instant::now();
        next_frame = if now > next_frame + period { now } else { next_frame + period };
        if let Some(wait) = next_frame.checked_duration_since(now).and_then(|d| d.checked_sub(std::time::Duration::from_millis(2))) { std::thread::sleep(wait); }

        frames += 1;
        if stat_t.elapsed().as_secs() >= 10 {
            log(&format!("fps {:.1} worst frame {:.1} ms private {:.1} MB", frames as f64 / stat_t.elapsed().as_secs_f64(), worst * 1000.0, os::private_mb()));
            frames = 0;
            worst = 0.0;
            stat_t = Instant::now();
        }
    }
    day.save();
    Ok(false)
}

/// `lilith-rs --headless-test <out.png>`: the renderer and overlay without a window or her files: a textured
/// quad in the Spine pipeline, a bubble with chips, the bar and sparkles, read back and checked.
pub fn headless_test() -> Result<(), String> {
    let out = std::env::args().skip_while(|a| a != "--headless-test").nth(1).unwrap_or_else(|| "headless.png".into());
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let (w, h) = (320u32, 480u32);
    let mut gfx = Gfx::new(&instance, None, w, h)?;
    println!("gpu {}", gfx.info);
    // a 4x4 page of 2x2 red/blue squares (premultiplied), drawn as a quad in world units. The blue has a little
    // green because texpresso's power iteration starts at (1,1,1) and collapses colour lines orthogonal to it.
    let mut px: Vec<u8> = (0..16).flat_map(|i: usize| if (i % 4 / 2 + i / 8) % 2 == 0 { [255u8, 0, 0, 255] } else { [0, 64, 255, 255] }).collect();
    gfx.set_texture(0, 4, 4, &mut px)?;
    let bc = rig::to_bc3(&px, 4, 4);
    gfx.set_texture_bc3(1, &bc)?;
    let slot0: usize = 0;
    let slot1: usize = 1;
    let quad = |x0: f32, y0: f32, x1: f32, y1: f32, slot: &usize| rusty_spine::controller::SkeletonCombinedRenderable {
        vertices: vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]], uvs: vec![[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]], indices: vec![0, 1, 2, 0, 2, 3],
        colors: vec![[1.0; 4]; 4], dark_colors: vec![[0.0, 0.0, 0.0, 1.0]; 4], blend_mode: rusty_spine::BlendMode::Normal, premultiplied_alpha: true,
        attachment_renderer_object: Some(slot as *const usize as *const rusty_spine::c::c_void),
    };
    let rs = [quad(-100.0, -200.0, 0.0, -100.0, &slot0), quad(0.0, -200.0, 100.0, -100.0, &slot1)];
    gfx.draw(&rs, (1.0, 0.0, 0.0), 1.0)?;
    let mut ui = Ui::new();
    ui.begin(w, h);
    let chips = ["Yes", "No", "Tell me more"];
    let hit = ui.bubble(&ui::Bubble { text: "Hi! I'm drawn by the Linux / macOS overlay. 日本語も大丈夫?", bottom: 200.0, opacity: 1.0, dpi: 1.0, chips: &chips, action: true, scroll: 0.0 });
    let (bar, _) = ui.bar(160.0, 260.0, 1.0, Some(3));
    ui.pill(160.0, 300.0, 1.0, "Voice 70%", 0.7, 1.0);
    ui.sparks(&[ui::Spark { x: 40.0, y: 440.0, size: 24.0, rot: 20.0, opacity: 1.0, dot: false }, ui::Spark { x: 80.0, y: 440.0, size: 12.0, rot: 0.0, opacity: 1.0, dot: true }]);
    gfx.overlay(ui.premultiplied(), w, h)?;
    gfx.present()?;
    let img = gfx.read_back()?;
    gfx.snapshot(std::path::Path::new(&out))?;
    let at = |x: u32, y: u32| { let i = ((y * w + x) * 4) as usize; [img[i], img[i + 1], img[i + 2], img[i + 3]] };
    // world (-75, -175) is window (85, 415) with zoom 1 centred at (160, 240): the middle of a 2x2 square
    let q = at(85, 415);
    let q2 = at(185, 415);
    let b = at(((hit.rect[0] + hit.rect[2]) / 2.0) as u32, (hit.rect[1] + 3.0) as u32);
    let corner = at(2, 2);
    println!("quad rgba {q:?}, bc3 quad {q2:?}, bubble {b:?}, corner {corner:?}, bubble {:?}, bar {bar:?}", hit.rect);
    let ok = q[3] == 255 && (q[0] > 200 || q[2] > 200) && q2[3] == 255 && (q2[0] > 200 || q2[2] > 200) && (q[0] > 200) == (q2[0] > 200) && b == [255, 255, 255, 255] && corner[3] == 0;
    if ok { println!("headless test passed: {out}"); Ok(()) } else { Err("headless render check failed".into()) }
}

/// `lilith-rs --window-test`: the real window, surface, tray and input without her files: the overlay (bubble, bar,
/// sparkles) on the see-through window for 8 s, then quit. Logs the GPU and how many clicks reached the window.
pub fn window_test(s: Arc<Shared>) {
    let r = (|| -> Result<(), String> {
        let (w, h) = { let z = s.window.inner_size(); (z.width.max(1), z.height.max(1)) };
        let surface = s.surface.lock().unwrap().take();
        let mut gfx = Back(&s, Gfx::new(&s.instance, surface, w, h)?);
        log(&format!("window test gpu {}", gfx.info));
        let mut ui = Ui::new();
        let dpi = super::monitors_cached().first().map_or(1.0, |m| m.scale) as f32;   // 2 on Retina
        let (t0, mut frames, mut clicks) = (Instant::now(), 0u32, 0u32);
        while t0.elapsed().as_secs() < 8 && !s.quit.load(SeqCst) {
            for e in std::mem::take(&mut *s.ev.lock().unwrap()) { if matches!(e, Ev::Down(..)) { clicks += 1; } }
            ui.begin(w, h);
            let chips = ["Yes", "No"];
            ui.bubble(&ui::Bubble { text: "Window test: see-through window, overlay text and chips.", bottom: h as f32 / 2.0, opacity: 1.0, dpi, chips: &chips, action: false, scroll: 0.0 });
            ui.bar(w as f32 / 2.0, h as f32 / 2.0 + 60.0 * dpi, dpi, None);
            gfx.overlay(ui.premultiplied(), w, h)?;
            gfx.present()?;
            frames += 1;
            std::thread::sleep(std::time::Duration::from_millis(33));
        }
        log(&format!("window test: {frames} frames, {clicks} clicks"));
        Ok(())
    })();
    if let Err(e) = r { log(&format!("window test failed: {e}")); *s.error.lock().unwrap() = Some(e); }
    s.quit.store(true, SeqCst);
    let _ = s.proxy.send_event(super::UserEv::Quit);
}
