//! The Lilith Spine 4.2 rig: load skel + atlas from the player's rip, decode pages downscaled on the fly
//! (PNG rows are box-filtered while decoding, so a 4096² page never sits in memory at full size),
//! play the game's outfits/animations, and give the renderer and the hit test the current meshes.
use rusty_spine::{
    c::*,
    controller::{SkeletonCombinedRenderable, SkeletonController, SkeletonControllerSettings},
    AnimationEvent, AnimationStateData, Atlas, Physics, SkeletonBinary, SkeletonData, Skin,
};
use std::collections::{HashMap, HashSet};
use std::ffi::{CStr, CString};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

pub const RIG_H: f64 = 4627.0;   // Lilith.skel height in units (= atlas pixels), pet.js RIG_H
pub const HEAD: f64 = lilith_core::settings::HEAD;
pub const T_BODY: usize = 0;
pub const T_FACE: usize = 1;
pub const BLINK: &str = "emoji_front_blink";

pub struct Outfit {
    pub name: &'static str, pub skins: &'static [&'static str], pub idle: &'static str, pub falling: &'static str, pub falled: &'static str,
    pub greet: &'static str, pub snap: &'static str, pub rub_head: &'static str, pub actions: &'static [&'static str],
}
pub static CASUAL: Outfit = Outfit { name: "casual", skins: &["default/casual", "default/glasses_none", "default/hat_none"], idle: "stand_casual_idle",
    falling: "stand_casual_falling", falled: "stand_casual_falled", greet: "stand_casual_greet", snap: "stand_casual_snap", rub_head: "stand_casual_rub_head",
    actions: &["stand_casual_lazy_wave", "stand_casual_shy_giggle", "stand_casual_pout", "stand_casual_think",
        "stand_casual_look_around", "stand_casual_stretch", "stand_casual_small_yawn", "stand_casual_blush",
        "stand_casual_squint", "stand_casual_confuse", "stand_casual_clap", "stand_casual_happy_sigh",
        "stand_casual_flirt", "stand_casual_rub_head", "stand_casual_pucker", "stand_casual_spread",
        "stand_casual_tense", "stand_casual_look_down", "stand_casual_fake_angry", "stand_casual_fake_wronged", "stand_casual_fake_cry",
        "stand_casual_stern_smile", "stand_casual_sneeze_tiny", "stand_casual_empty_hands", "stand_casual_arrange", "stand_casual_intro",
        "stand_casual_magic_cast", "stand_casual_rub_face"] };
pub static PAJAMAS: Outfit = Outfit { name: "pajamas", skins: &["default/pajamas", "default/glasses_none", "default/hat_none"], idle: "stand_pajamas_idle",
    falling: "stand_pajamas_falling", falled: "stand_pajamas_falled", greet: "stand_pajamas_stretch", snap: "stand_pajamas_snap", rub_head: "stand_pajamas_rub_head",
    actions: &["stand_pajamas_stretch", "stand_pajamas_yawn", "stand_pajamas_tsundere", "stand_pajamas_rub_head",
        "stand_pajamas_drowsy_slump", "stand_pajamas_music"] };
pub fn outfit(name: &str) -> &'static Outfit { if name == "pajamas" { &PAJAMAS } else { &CASUAL } }
/// Claude Code event -> [casual, pajamas] animation (pet.js CLAUDE_ANIM).
pub const CLAUDE_ANIM: &[(&str, [&str; 2])] = &[
    ("SessionStart", ["stand_casual_greet", "stand_pajamas_stretch"]), ("UserPromptSubmit", ["stand_casual_think", "stand_pajamas_rub_head"]),
    ("Edit", ["stand_casual_arrange", "stand_pajamas_music"]), ("Read", ["stand_casual_look_around", "stand_pajamas_rub_head"]),
    ("Bash", ["stand_casual_magic_cast", "stand_pajamas_magic_cast"]), ("Notification", ["stand_casual_screen_peek", "stand_pajamas_tsundere"]),
    ("Stop", ["stand_casual_clap", "stand_pajamas_stretch"])];
/// Notice mood -> [casual, pajamas] animation (pet.js MOOD).
pub const MOOD_ANIM: &[(&str, [&str; 2])] = &[("magic", ["stand_casual_magic_cast", "stand_pajamas_magic_cast"]),
    ("sad", ["stand_casual_fake_wronged", "stand_pajamas_tsundere"]), ("confuse", ["stand_casual_confuse", "stand_pajamas_rub_head"]),
    ("happy", ["stand_casual_clap", "stand_pajamas_stretch"])];
const ARM_MIX: f32 = 0.08;   // short blend when the next pose starts with other arm sprites (pet.js armSwap)
pub const PAT_START: f32 = 0.7667;   // rub_head loops this span while you keep patting
pub const PAT_END: f32 = 1.9667;
const LOOK_X: f32 = 85.0;   // face_front offset at full turn, skeleton units (pet.js)
const LOOK_Y: f32 = 15.0;

/// A decoded atlas page, premultiplied RGBA at `scale` of the file size. `rgba` is dropped after GPU upload.
pub struct Page { pub w: u32, pub h: u32, pub rgba: Option<Vec<u8>>, pub bc3: Option<Bc3Page>, mask: Vec<u8>, mw: u32, mh: u32 }

/// GPU-ready page: BC3 (DXT5) mip chain, top level padded to a multiple of 4 (uv_scale maps the original uvs into it).
pub struct Bc3Page { pub w: u32, pub h: u32, pub uv_scale: [f32; 2], pub levels: Vec<Vec<u8>> }

/// Premultiplied box-filter halving (exact for PMA); odd edges repeat the last texel.
pub(crate) fn half(src: &[u8], w: u32, h: u32) -> (Vec<u8>, u32, u32) {
    let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
    let mut out = vec![0u8; (nw * nh * 4) as usize];
    for y in 0..nh { for x in 0..nw {
        for c in 0..4 {
            let at = |xx: u32, yy: u32| src[((yy.min(h - 1) * w + xx.min(w - 1)) * 4 + c) as usize] as u32;
            let s = at(2 * x, 2 * y) + at(2 * x + 1, 2 * y) + at(2 * x, 2 * y + 1) + at(2 * x + 1, 2 * y + 1);
            out[((y * nw + x) * 4 + c) as usize] = ((s + 2) / 4) as u8;
        }
    } }
    (out, nw, nh)
}

/// RGBA page -> BC3 mip chain. 4x smaller than RGBA8 on the GPU (plan section 0 memory cap).
pub fn to_bc3(rgba: &[u8], w: u32, h: u32) -> Bc3Page {
    let (pw, ph) = (w.div_ceil(4) * 4, h.div_ceil(4) * 4);
    let mut img = vec![0u8; (pw * ph * 4) as usize];
    for y in 0..h as usize { img[y * pw as usize * 4..][..w as usize * 4].copy_from_slice(&rgba[y * w as usize * 4..][..w as usize * 4]); }
    let params = texpresso::Params { algorithm: texpresso::Algorithm::RangeFit, ..Default::default() };
    let (mut cur, mut cw, mut ch) = (img, pw, ph);
    let mut levels = vec![];
    loop {
        let mut out = vec![0u8; texpresso::Format::Bc3.compressed_size(cw as usize, ch as usize)];
        texpresso::Format::Bc3.compress(&cur, cw as usize, ch as usize, params, &mut out);
        levels.push(out);
        if cw == 1 && ch == 1 { break; }
        (cur, cw, ch) = half(&cur, cw, ch);
    }
    Bc3Page { w: pw, h: ph, uv_scale: [w as f32 / pw as f32, h as f32 / ph as f32], levels }
}
const MASK_DIV: u32 = 4;   // hit-test mask: one byte per 4x4 texels of the downscaled page

impl Page {
    /// Alpha (0..255) near uv, from the coarse mask (kept after upload; ~64 KB per page at 1024²).
    pub fn alpha_at(&self, u: f32, v: f32) -> u8 {
        let x = ((u.clamp(0.0, 1.0) * self.mw as f32) as u32).min(self.mw - 1);
        let y = ((v.clamp(0.0, 1.0) * self.mh as f32) as u32).min(self.mh - 1);
        self.mask[(y * self.mw + x) as usize]
    }
}

/// pet.js textureScale: about 2 texels per screen pixel at the current window height, power of two, 1/16..1.
/// step: +1 high, -1 low (tray -> Render quality).
pub fn texture_scale(window_h_px: f64, step: i32) -> f64 {
    let zoom = (RIG_H * HEAD * 1.04) / window_h_px;
    2f64.powi(((2.0 / zoom).log2().ceil() as i32) + step).clamp(1.0 / 16.0, 1.0)
}

/// Decode a PNG to premultiplied RGBA, box-filtered down by 2^k while reading rows.
pub fn decode_scaled(path: &Path, k: u32) -> Result<Page, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut dec = png::Decoder::new(std::io::BufReader::new(file));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = dec.read_info().map_err(|e| e.to_string())?;
    let info = reader.info();
    let (sw, sh, interlaced) = (info.width, info.height, info.interlaced);
    let f = 1u32 << k;
    let (w, h) = ((sw / f).max(1), (sh / f).max(1));
    let (ct, _) = reader.output_color_type();
    let ch = match ct { png::ColorType::Rgba => 4, png::ColorType::Rgb => 3, png::ColorType::GrayscaleAlpha => 2, png::ColorType::Grayscale => 1, _ => return Err("unsupported PNG colour type".into()) };
    let mut acc = vec![0u32; (w * 4) as usize];
    let mut out = vec![0u8; (w * h * 4) as usize];
    let push_row = |y: u32, row: &[u8], acc: &mut Vec<u32>, out: &mut Vec<u8>| {
        let oy = y / f;
        if oy >= h { return; }
        for ox in 0..w {
            for dx in 0..f {
                let sx = (ox * f + dx) as usize;
                if sx >= sw as usize { break; }
                let p = &row[sx * ch..sx * ch + ch];
                let (r, g, b, a) = match ch { 4 => (p[0], p[1], p[2], p[3]), 3 => (p[0], p[1], p[2], 255), 2 => (p[0], p[0], p[0], p[1]), _ => (p[0], p[0], p[0], 255) };
                let i = (ox * 4) as usize;
                acc[i] += r as u32; acc[i + 1] += g as u32; acc[i + 2] += b as u32; acc[i + 3] += a as u32;
            }
        }
        if y % f == f - 1 || y == sh - 1 {
            let n = f * f;
            let base = (oy * w * 4) as usize;
            for (i, a) in acc.iter_mut().enumerate() { out[base + i] = (*a / n) as u8; *a = 0; }
        }
    };
    if interlaced {
        let mut buf = vec![0u8; reader.output_buffer_size()];
        let fi = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
        for y in 0..sh { let s = y as usize * fi.line_size; push_row(y, &buf[s..s + fi.line_size], &mut acc, &mut out); }
    } else {
        let mut y = 0;
        while let Some(row) = reader.next_row().map_err(|e| e.to_string())? { push_row(y, row.data(), &mut acc, &mut out); y += 1; }
    }
    let (mw, mh) = ((w / MASK_DIV).max(1), (h / MASK_DIV).max(1));
    let mut mask = vec![0u8; (mw * mh) as usize];
    for y in 0..h { for x in 0..w {
        let a = out[((y * w + x) * 4 + 3) as usize];
        let m = &mut mask[((y / MASK_DIV).min(mh - 1) * mw + (x / MASK_DIV).min(mw - 1)) as usize];
        *m = (*m).max(a);
    } }
    Ok(Page { w, h, rgba: Some(out), bc3: None, mask, mw, mh })
}

pub struct Rig {
    pub ctl: SkeletonController,
    /// One slot per atlas page; only the pages the worn skins use are decoded (plan: on-demand).
    pub pages: Vec<Option<Page>>,
    paths: Vec<PathBuf>,
    k: u32,
    _atlas: Arc<Atlas>,
    pub data: Arc<SkeletonData>,
    pub outfit: &'static Outfit,
    /// Dragged out of bed she keeps her pillow (pajamas + 'default/bedding').
    pub bedding: bool,
    worn: Option<Skin>,
    lend: Skin,                      // casual arm sprites lent to the pajamas (stand_pajamas_yawn raises them)
    own_eyes: HashSet<String>,       // body poses that key the eye slots: no emoji face on top
    arm_slots: Vec<usize>,
    arm_start: HashMap<String, Vec<String>>,
    probe: *mut spSkeleton,
    starts: std::rc::Rc<std::cell::RefCell<Vec<usize>>>,   // track entries started during the last state update
    /// Sound effects to play: the rig's audio events, or a clip for an animation that has none (life.js initVoices).
    pub sounds: std::rc::Rc<std::cell::RefCell<Vec<String>>>,
    /// show_text / show_voice events of the opening's show_* gestures (setup.js cue), drained by the pet.
    pub cues: std::rc::Rc<std::cell::RefCell<Vec<String>>>,
    with_audio: HashSet<String>,
    /// While Some: rub_head on this entry loops PAT_START..PAT_END.
    pub pat: Option<usize>,
    /// Head turn toward the cursor, -1..1 each (applied on face_front after the animation).
    pub look: (f32, f32),
    looked: Option<(f32, f32)>,
    /// pet.js smoothLoop: each pass of this body animation is queued as a new entry crossfading out of the last.
    smooth: Option<String>,
    /// Tucked lean toward the visible side, degrees (eased toward lean_to).
    lean: f32,
    pub lean_to: f32,
    tuck_right: bool,
    /// Prop skins on top of the outfit (sofa, bedding) while a routine uses them (demo.js skinsFor).
    pub props: Vec<&'static str>,
    /// Wide poses (sofa, bed) are framed in a resized window: (x, y, w, h) skeleton units. None = standing frame.
    pub frame: Option<[f32; 4]>,
    /// The standing frame: the skeleton's own bounds, grown on macOS / Linux to hold her standing idle. The macOS game's
    /// skeleton says her feet end ~490 units above where they are drawn (hair ~150 below), so the window cut her feet off.
    pub stand: [f32; 4],
    /// Skeleton units the camera moves up (sitting on a window's edge: the window drops by the same amount).
    pub seat_shift: f32,
    /// Window px of extra headroom above her while sitting / lying on a window (her scale stays).
    pub head_up: f64,
    /// Visual size / window size while a resize animates (1 = fills the window); her feet stay on the window's bottom.
    pub vis: f64,
    held: bool,
}

/// life.js: stand_casual_sit_down ends with root.y = -SIT_DROP; the sit_* loops are authored at root 0, so it is held.
pub const SIT_DROP: f32 = 2157.0;
/// Root holds that put her thigh tops / hair tips on the ground line lying (life.js, measured).
pub const LIE_THIGH: f32 = 2264.0;
pub const LIE_HAIR: f32 = 2032.0;
const SIT_LOOPS: &[&str] = &["sit_casual_idle", "sit_casual_shake_leg", "sit_casual_turnhead"];
const LIE_LOOPS: &[&str] = &["lie_pajamas_idle", "lie_pajamas_shake_leg", "lie_pajamas_flirt", "lie_pajamas_snap"];

pub const PEEK_IDLE: &str = "stand_casual_peek_idle";
const LOOP_MIX: f32 = 0.8;
const LEAN_DEG: f32 = 12.0;
const LEAN_SHIFT: f32 = 220.0;   // skeleton units toward the hidden side

static NEXT_PAGE: AtomicUsize = AtomicUsize::new(0);
static PAGE_PATHS: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

impl Rig {
    /// rip: the LilithRip folder. scale: texture_scale(). Pages decode in parallel.
    pub fn load(rip: &Path, scale: f64) -> Result<Rig, String> {
        // page ids index this rig's `pages`: a reload (new size, quality, screen) starts again at 0, else every page is out of range
        NEXT_PAGE.store(0, Ordering::SeqCst);
        PAGE_PATHS.lock().unwrap().clear();
        rusty_spine::extension::set_create_texture_cb(|page, path| {
            let i = NEXT_PAGE.fetch_add(1, Ordering::SeqCst);
            PAGE_PATHS.lock().unwrap().push(PathBuf::from(path));
            page.renderer_object().set(i);
        });
        rusty_spine::extension::set_dispose_texture_cb(|page| unsafe { page.renderer_object().dispose::<usize>() });
        let spine = rip.join("spine");
        let atlas = Arc::new(Atlas::new_from_file(spine.join("Lilith.atlas")).map_err(|e| format!("atlas: {e}"))?);
        let paths = std::mem::take(&mut *PAGE_PATHS.lock().unwrap());
        let k = (-scale.log2()).round().max(0.0) as u32;
        let skel = std::fs::read(spine.join("Lilith.skel")).map_err(|e| format!("skel: {e}"))?;
        let data = Arc::new(SkeletonBinary::new(atlas.clone()).read_skeleton_data(&skel).map_err(|e| format!("skel: {e}"))?);
        let mut sd = AnimationStateData::new(data.clone());
        sd.set_default_mix(0.4);   // softer blends between actions (pet.js)
        let ctl = SkeletonController::new(data.clone(), Arc::new(sd))
            .with_settings(SkeletonControllerSettings::new().with_premultiplied_alpha(true));
        let pages = paths.iter().map(|_| None).collect();
        let mut ctl = ctl;
        let starts = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let q = starts.clone();
        let sounds = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let snd = sounds.clone();
        let cues = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let cq = cues.clone();
        // Start also fires inside set_animation, and an entry replaced before the next update is disposed: drop it from the queue
        ctl.animation_state.set_listener(move |_, ev| match ev {
            AnimationEvent::Start { track_entry } => q.borrow_mut().push(track_entry.c_ptr() as usize),
            AnimationEvent::Dispose { track_entry } => q.borrow_mut().retain(|&e| e != track_entry.c_ptr() as usize),
            AnimationEvent::Event { track_entry, event, .. } => unsafe {
                let d = (*event.c_ptr()).data;
                if track_entry.track_index() == T_BODY && !d.is_null() && !(*d).name.is_null() {
                    let n = CStr::from_ptr((*d).name).to_string_lossy();
                    if n.starts_with("show_") || n == "loop_end" { cq.borrow_mut().push(n.into_owned()); }
                }
                if track_entry.track_index() == T_BODY && !d.is_null() && !(*d).audioPath.is_null() {
                    let p = CStr::from_ptr((*d).audioPath).to_string_lossy();
                    let k = p.rsplit('/').next().unwrap_or("").trim_end_matches(".mp3").trim_end_matches(".MP3").to_owned();
                    let k = EVT_CLIP.iter().find(|(c, _)| *c == k).map_or(k, |(_, e)| (*e).to_owned());
                    if !k.is_empty() { snd.borrow_mut().push(k); }
                }
            },
            _ => {}
        });
        let (own_eyes, arm_slots, lend, with_audio) = unsafe { rig_tables(data.c_ptr()) };
        let probe = unsafe { spSkeleton_create(data.c_ptr()) };
        let mut rig = Rig { ctl, pages, paths, k, _atlas: atlas, data, outfit: &CASUAL, bedding: false, worn: None, lend, own_eyes, arm_slots,
            arm_start: HashMap::new(), probe, starts, sounds, cues, with_audio, pat: None, look: (0.0, 0.0), looked: None, smooth: None, lean: 0.0, lean_to: 0.0, tuck_right: false, props: vec![], frame: None, stand: [0.0; 4], seat_shift: 0.0, head_up: 0.0, vis: 1.0, held: false };
        rig.apply_outfit(&CASUAL);
        rig.idle();
        let d = [rig.data.x(), rig.data.y(), rig.data.width(), rig.data.height()];
        rig.stand = d;
        // shortcut: not measured on Windows, whose skeleton header already holds her (keeps 2.0's framing exact there)
        #[cfg(not(windows))]
        if let Some(b) = rig.sample_bounds(&[CASUAL.idle]) {
            let (x0, y0) = (d[0].min(b[0]), d[1].min(b[1]));
            let (x1, y1) = ((d[0] + d[2]).max(b[0] + b[2]), (d[1] + d[3]).max(b[1] + b[3]));
            rig.stand = [x0, y0, x1 - x0, y1 - y0];
            if rig.stand != d { crate::log_line(&format!("standing frame {:?} (skeleton says {:?})", rig.stand, d)); }
        }
        rig.load_pages(&rig.pages_for(&CASUAL))?;
        Ok(rig)
    }

    /// Atlas pages used by the default skin plus an outfit's skins (every attachment an animation can switch to).
    pub fn pages_for(&self, o: &Outfit) -> std::collections::BTreeSet<usize> {
        let mut out = std::collections::BTreeSet::new();
        for name in std::iter::once("default").chain(o.skins.iter().copied()) {
            let Some(skin) = self.data.find_skin(name) else { continue };
            for e in skin.attachments() { attachment_pages(&e.attachment, &mut out); }
        }
        out
    }

    /// The loaded pages' files and the box-filter step for a new texture scale (decoded off the render thread).
    pub fn page_job(&self, scale: f64) -> (u32, Vec<(usize, PathBuf)>) {
        let k = (-scale.log2()).round().max(0.0) as u32;
        (k, self.pages.iter().enumerate().filter(|(_, p)| p.is_some()).map(|(i, _)| (i, self.paths[i].clone())).collect())
    }
    /// Pages from page_job: later page loads (outfit changes) use the new step too.
    pub fn swap_page(&mut self, k: u32, i: usize, p: Page) { self.k = k; self.pages[i] = Some(p); }

    /// Decode the given pages in parallel (those not loaded yet). New ones come back with `rgba` set for upload.
    pub fn load_pages(&mut self, want: &std::collections::BTreeSet<usize>) -> Result<Vec<usize>, String> {
        let todo: Vec<usize> = want.iter().copied().filter(|&i| i < self.pages.len() && self.pages[i].is_none()).collect();
        let (paths, k) = (&self.paths, self.k);
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8);
        let decoded: Vec<(usize, Result<Page, String>)> = std::thread::scope(|s| {
            let hs: Vec<_> = todo.chunks(todo.len().div_ceil(threads).max(1)).map(|c| s.spawn(move || c.iter().map(|&i| (i, decode_scaled(&paths[i], k).map(|mut p| {
                // compress in the same worker: the RGBA page is freed before the next one is decoded
                if let Some(px) = p.rgba.take() { p.bc3 = Some(to_bc3(&px, p.w, p.h)); }
                p
            }))).collect::<Vec<_>>())).collect();
            hs.into_iter().flat_map(|h| h.join().unwrap()).collect()
        });
        for (i, p) in decoded { self.pages[i] = Some(p?); }
        Ok(todo)
    }

    /// Wear an outfit: its skins, plus the lent arms and the pillow for pajamas. Skin only: no greet (pet.js applyOutfit quiet).
    pub fn apply_outfit(&mut self, o: &'static Outfit) {
        self.outfit = o;
        let mut skin = Skin::new("combined");
        let pj = std::ptr::eq(o, &PAJAMAS);
        let extra: Vec<&str> = if pj && self.bedding { vec!["default/bedding"] } else { vec![] };
        for name in o.skins.iter().chain(&extra).chain(&self.props) {
            match self.data.find_skin(name) { Some(sk) => unsafe { skin.add_skin(&sk) }, None => crate::log_line(&format!("missing skin {name}")) }
        }
        if pj { unsafe { skin.add_skin(&self.lend) }; }
        unsafe {
            spSkeleton_setSkin(self.ctl.skeleton.c_ptr(), skin.c_ptr());
            spSkeleton_setSlotsToSetupPose(self.ctl.skeleton.c_ptr());
        }
        self.arm_start.clear();   // start sprites depend on the skin
        self.worn = Some(skin);   // the previous combined skin is freed only after the skeleton let go of it
    }

    /// Whether an animation keys show_* events (the opening's cue points).
    pub fn has_cue_events(&self, anim: &str) -> bool {
        let Some(a) = self.find_anim(anim) else { return false };
        unsafe {
            let tl = (*a).timelines;
            (0..(*tl).size as usize).any(|i| {
                let t = *(*tl).items.add(i);
                if (*t).type_0 != SP_TIMELINE_EVENT { return false; }
                let et = t.cast::<spEventTimeline>();
                (0..(*t).frameCount as usize).any(|k| { let ev = *(*et).events.add(k); !ev.is_null() && CStr::from_ptr((*(*ev).data).name).to_bytes().starts_with(b"show_") })
            })
        }
    }

    pub fn duration(&self, anim: &str) -> f32 { self.find_anim(anim).map_or(0.0, |a| unsafe { (*a).duration }) }
    pub fn has(&self, anim: &str) -> bool { self.data.animations().any(|a| a.name() == anim) }

    pub fn idle(&mut self) {
        let o = self.outfit;
        let _ = self.ctl.animation_state.set_animation_by_name(T_BODY, o.idle, true);
        let _ = self.ctl.animation_state.set_animation_by_name(T_FACE, BLINK, true);
    }

    /// Start a body action (face cleared: actions key their own expressions). Returns the entry, None if the rig lacks it.
    pub fn play(&mut self, anim: &str, looped: bool) -> Option<usize> {
        if !self.has(anim) { crate::log_line(&format!("missing anim {anim}")); return None; }
        self.ctl.animation_state.set_empty_animation(T_FACE, 0.2);
        self.ctl.animation_state.set_animation_by_name(T_BODY, anim, looped).ok().map(|e| e.c_ptr() as usize)
    }

    /// The entry now on a track and its animation name.
    pub fn current(&self, track: usize) -> Option<(usize, String)> {
        unsafe {
            let st = self.ctl.animation_state.c_ptr();
            if track >= (*st).tracksCount as usize { return None; }
            let e = *(*st).tracks.add(track);
            if e.is_null() || (*e).animation.is_null() { return None; }
            Some((e as usize, CStr::from_ptr((*(*e).animation).name).to_string_lossy().into_owned()))
        }
    }

    /// No pose with its own eyes on the body track: an emoji face may go on top (pet.js faceFree).
    pub fn face_free(&self) -> bool { self.current(T_BODY).is_none_or(|(_, n)| !self.own_eyes.contains(&n)) }

    /// A one-shot entry that has played to its end (pet.js listener.complete).
    pub fn finished(&self, entry: usize) -> bool {
        let e = entry as *mut spTrackEntry;
        unsafe { (*e).loop_0 == 0 && (*e).trackTime >= (*e).animationEnd - (*e).animationStart }
    }

    pub fn set_mix_duration(&mut self, entry: usize, d: f32) { unsafe { (*(entry as *mut spTrackEntry)).mixDuration = d } }
    /// Jump an entry back to t (a loop inside an animation: the music sway's loop / loop_end).
    pub fn rewind(&mut self, entry: usize, t: f32) { unsafe { let e = entry as *mut spTrackEntry; (*e).trackTime = t; (*e).animationLast = t; (*e).nextAnimationLast = t; } }
    pub fn set_reverse(&mut self, entry: usize) { unsafe { (*(entry as *mut spTrackEntry)).reverse = 1 } }
    /// The root hold for the lie_* loops (authored ~2000 units above the root): her thighs on the ground line.
    pub fn lie_rest(&self) -> f32 { LIE_THIGH - self.data.y() }
    pub fn set_track_time(&mut self, entry: usize, t: f32) { unsafe { (*(entry as *mut spTrackEntry)).trackTime = t } }

    /// World position of a bone (after the last update).
    pub fn bone(&self, name: &str) -> Option<(f64, f64)> {
        self.ctl.skeleton.find_bone(name).map(|b| (b.world_x() as f64, b.world_y() as f64))
    }

    /// Does this pose start with other arm sprites than she wears now? (pet.js armSwap)
    fn arm_swap(&mut self, anim: *mut spAnimation) -> bool {
        if anim.is_null() || self.arm_slots.is_empty() { return false; }
        let name = unsafe { CStr::from_ptr((*anim).name).to_string_lossy().into_owned() };
        let names = |sk: *mut spSkeleton, slots: &[usize]| -> Vec<String> { slots.iter().map(|&i| unsafe {
            let a = (**(*sk).slots.add(i)).attachment;
            if a.is_null() { String::new() } else { CStr::from_ptr((*a).name).to_string_lossy().into_owned() }
        }).collect() };
        if !self.arm_start.contains_key(&name) {
            let sk = self.probe;
            let start = unsafe {
                (*sk).skin = std::ptr::null_mut();   // its last skin may be a freed combined skin
                spSkeleton_setSkin(sk, (*self.ctl.skeleton.c_ptr()).skin);
                spSkeleton_setToSetupPose(sk);
                spSkeleton_setSlotsToSetupPose(sk);
                spAnimation_apply(anim, sk, 0.0, 0.0, 0, std::ptr::null_mut(), std::ptr::null_mut(), 1.0, SP_MIX_BLEND_SETUP, SP_MIX_DIRECTION_IN);
                names(sk, &self.arm_slots)
            };
            self.arm_start.insert(name.clone(), start);
        }
        names(self.ctl.skeleton.c_ptr(), &self.arm_slots) != self.arm_start[&name]
    }

    /// pet.js state 'start' listener: attachments swap halfway through a blend, a pose with its own eyes drops the
    /// emoji face, and a blend into other arm sprites is short.
    fn on_start(&mut self, entry: usize) {
        let e = entry as *mut spTrackEntry;
        unsafe {
            (*e).mixAttachmentThreshold = 0.5;
            (*e).mixDrawOrderThreshold = 0.5;
            if (*e).trackIndex as usize != T_BODY || (*e).animation.is_null() { return; }
            let name = CStr::from_ptr((*(*e).animation).name).to_string_lossy().into_owned();
            if !self.with_audio.contains(&name) && !name.ends_with("_greet") {
                let clip = ANIM_CLIP.iter().find(|(a, _)| *a == name).map_or(name.as_str(), |(_, c)| c);
                self.sounds.borrow_mut().push(clip.to_owned());   // the caller skips names without a file
            }
            if self.smooth.as_deref() == Some(name.as_str()) {
                let _ = self.ctl.animation_state.add_animation_by_name(T_BODY, &name, false, 0.0);
            }
            if self.own_eyes.contains(&name) && self.current(T_FACE).is_some_and(|(_, f)| f != BLINK) {
                self.ctl.animation_state.set_empty_animation(T_FACE, 0.1);
            }
            if !(*e).mixingFrom.is_null() && self.arm_swap((*e).animation) { (*e).mixDuration = (*e).mixDuration.min(ARM_MIX); }
        }
    }

    /// OS window movement fed to the physics rig in the same frame (units = atlas units per pixel).
    pub fn physics_translate(&mut self, dx_px: f64, dy_px: f64, units: f64) {
        unsafe { rusty_spine::c::spSkeleton_physicsTranslate(self.ctl.skeleton.c_ptr(), (dx_px * units) as f32, (-dy_px * units) as f32) };
    }

    /// pet.js frameUpdate order: take last frame's head turn out, advance, react to started entries, keep a pat looping,
    /// apply, turn the head toward the cursor, then physics.
    pub fn update(&mut self, dt: f32) {
        let dt = dt.min(1.0 / 20.0);   // a stalled frame must not make her jump ahead
        let face = self.ctl.skeleton.find_bone("face_front").map(|b| b.c_ptr());
        if let (Some((x, y)), Some(f)) = (self.looked.take(), face) { unsafe { (*f).x -= x; (*f).y -= y; } }
        self.ctl.animation_state.update(dt);
        let started: Vec<usize> = std::mem::take(&mut *self.starts.borrow_mut());
        for e in started { self.on_start(e); }
        if let Some(p) = self.pat {
            match self.current(T_BODY) {
                Some((e, _)) if e == p => unsafe { let e = e as *mut spTrackEntry; if (*e).trackTime > PAT_END { (*e).trackTime = PAT_START; (*e).animationLast = PAT_START; } },
                _ => self.pat = None,
            }
        }
        self.ctl.animation_state.apply(&mut self.ctl.skeleton);
        // pet.js frameUpdate: the rig only walks facing left (mirrored for right), and walk root motion goes to the
        // window, not the drawing
        let mut walking = false;
        if let Some(t) = self.ctl.animation_state.get_current(T_BODY) {
            let mut e = t.c_ptr();
            while !e.is_null() {
                let a = unsafe { (*e).animation };
                if !a.is_null() && unsafe { CStr::from_ptr((*a).name) }.to_bytes().windows(5).any(|w| w == b"_walk") { walking = true; }
                e = unsafe { (*e).mixingFrom };
            }
        }
        let right_walk = self.current(T_BODY).is_some_and(|(_, n)| n.starts_with("right_casual_walk"));
        let sk = self.ctl.skeleton.c_ptr();
        unsafe {
            (*sk).scaleX = if self.tuck_right || right_walk { -1.0 } else { 1.0 };
            if walking { let r = (*sk).root; (*r).x = (*(*r).data).x; }
        }
        // life.js lifeTick: the seated / lying loops hold the root down; anything else gets it back
        let hold = self.current(T_BODY).and_then(|(_, n)| if SIT_LOOPS.contains(&n.as_str()) { Some(SIT_DROP) } else if LIE_LOOPS.contains(&n.as_str()) { Some(self.lie_rest()) } else { None });
        unsafe {
            let r = (*sk).root;
            match hold { Some(y) => { (*r).y = -y; self.held = true; } None if self.held => { (*r).y = 0.0; self.held = false; } None => {} }
        }
        // root isn't keyed by any peek/idle animation: the lean is ours
        self.lean += (self.lean_to - self.lean) * (dt * 5.0).min(1.0);
        if self.lean.abs() > 0.05 || self.lean_to != 0.0 {
            unsafe { let r = (*self.ctl.skeleton.c_ptr()).root; (*r).rotation = -self.lean; (*r).x = -LEAN_SHIFT * self.lean / LEAN_DEG; }
        } else if self.lean != 0.0 {
            self.lean = 0.0;
            unsafe { let r = (*self.ctl.skeleton.c_ptr()).root; (*r).rotation = 0.0; (*r).x = 0.0; }
        }
        if let Some(f) = face {
            if self.look.0.abs() >= 0.002 || self.look.1.abs() >= 0.002 {
                let (x, y) = (self.look.0 * LOOK_X * self.ctl.skeleton.scale_x(), self.look.1 * LOOK_Y);   // mirrored skeleton: +x is screen-left
                unsafe { (*f).x += x; (*f).y += y; }
                self.looked = Some((x, y));
            }
        }
        self.ctl.skeleton.update(dt);
        self.ctl.skeleton.update_world_transform(Physics::Update);
    }

    /// pet.js onTuckComplete: rebuild the pose while she's faded out. Tucked: the peek loop (keys its own eyes and
    /// blink), mirrored on the right edge so she faces into the screen, leaning so both eyes show. Back: plain standing.
    pub fn tuck_pose(&mut self, on: bool, right: bool) {
        self.pat = None;
        self.look = (0.0, 0.0);
        self.looked = None;
        self.ctl.animation_state.clear_tracks();
        self.ctl.skeleton.set_to_setup_pose();
        let sk = self.ctl.skeleton.c_ptr();
        self.tuck_right = on && right;
        unsafe { (*sk).scaleX = if self.tuck_right { -1.0 } else { 1.0 }; }
        if on && self.has(PEEK_IDLE) {
            unsafe { spAnimationStateData_setMixByName((*self.ctl.animation_state.c_ptr()).data, c"stand_casual_peek_idle".as_ptr(), c"stand_casual_peek_idle".as_ptr(), LOOP_MIX); }
            self.smooth = Some(PEEK_IDLE.into());
            let _ = self.ctl.animation_state.set_animation_by_name(T_BODY, PEEK_IDLE, false);
            self.lean_to = LEAN_DEG;
        } else {
            self.smooth = None;
            self.lean = 0.0;
            self.lean_to = 0.0;
            unsafe { let r = (*sk).root; (*r).rotation = 0.0; (*r).x = (*(*r).data).x; (*r).y = (*(*r).data).y; }
            self.idle();
        }
    }

    pub fn renderables(&mut self) -> Vec<SkeletonCombinedRenderable> { self.ctl.combined_renderables() }

    /// Camera framing from pet.js frameRender: (zoom = units per pixel, centre x, centre y) for a W x H px window.
    pub fn camera(&self, w: f64, h: f64) -> (f64, f64, f64) {
        let [fx, fy, fw, fh] = self.frame.unwrap_or(self.stand).map(|v| v as f64);
        let zoom = (fw / (w * self.vis)).max(fh * HEAD / (h * self.vis - self.head_up)) * 1.04;   // sitting headroom doesn't rescale her
        let sx = self.ctl.skeleton.scale_x() as f64;
        (zoom, sx * (fx + fw / 2.0), fy + h * zoom / 2.0 - self.seat_shift as f64)
    }

    /// Units per window px at the standing frame (demo.js unitsPerDip): a framed window keeps her scale.
    pub fn units_per_px(&self, w: f64, h: f64) -> f64 { (self.stand[2] as f64 / w).max(self.stand[3] as f64 * HEAD / h) }

    /// Union of these animations' bounds (9 samples each) with the worn skin; rest: the pose whose lowest point is
    /// the floor (life.js frameFor). None when they fit the standing frame.
    pub fn bounds_of(&mut self, anims: &[&str], rest: Option<&str>) -> Option<[f32; 4]> {
        let f = self.sample_bounds(anims)?;
        let d = &self.data;
        let pad = 1.15;
        if f[0] >= d.x() - d.width() * (pad - 1.0) && f[0] + f[2] <= d.x() + d.width() * pad && f[1] >= d.y() - 50.0 && f[1] + f[3] <= d.y() + d.height() * pad { return None; }
        match rest.and_then(|r| self.sample_bounds(&[r])) {
            Some(g) if g[1] > f[1] => Some([f[0], g[1], f[2], f[3] - (g[1] - f[1])]),
            _ => Some(f),
        }
    }

    /// The lowest point per sample (life.js onFeetAt): the time from which her toes stay on the toe line.
    pub fn on_feet_at(&mut self, anim: &str) -> f32 {
        let Some(a) = self.find_anim(anim) else { return 0.0 };
        const N: usize = 40;
        let dur = unsafe { (*a).duration };
        let low: Vec<f32> = (0..=N).map(|i| self.pose_bounds(a, dur * i as f32 / N as f32).map_or(f32::MAX, |b| b[1])).collect();
        let y = self.data.y();
        let mut k = N;
        while k > 0 && (low[k - 1] - y).abs() < 15.0 { k -= 1; }
        (dur * k as f32 / N as f32).min(dur * 0.9)
    }

    fn find_anim(&self, name: &str) -> Option<*mut spAnimation> {
        let c = CString::new(name).ok()?;
        let a = unsafe { spSkeletonData_findAnimation(self.data.c_ptr(), c.as_ptr()) };
        (!a.is_null()).then_some(a)
    }

    fn sample_bounds(&mut self, anims: &[&str]) -> Option<[f32; 4]> {
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for n in anims {
            let Some(a) = self.find_anim(n) else { continue };
            let dur = unsafe { (*a).duration };
            for i in 0..=8 {
                if let Some(b) = self.pose_bounds(a, dur * i as f32 / 8.0) { x0 = x0.min(b[0]); y0 = y0.min(b[1]); x1 = x1.max(b[0] + b[2]); y1 = y1.max(b[1] + b[3]); }
            }
        }
        (x0 < x1).then_some([x0, y0, x1 - x0, y1 - y0])
    }

    /// Bounds of every visible attachment of the probe skeleton posed at time t (worn skin).
    fn pose_bounds(&mut self, a: *mut spAnimation, t: f32) -> Option<[f32; 4]> {
        let sk = self.probe;
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        let mut v = vec![0f32; 64];
        unsafe {
            (*sk).skin = std::ptr::null_mut();
            spSkeleton_setSkin(sk, (*self.ctl.skeleton.c_ptr()).skin);
            spSkeleton_setToSetupPose(sk);
            spSkeleton_setSlotsToSetupPose(sk);
            spAnimation_apply(a, sk, 0.0, t, 0, std::ptr::null_mut(), std::ptr::null_mut(), 1.0, SP_MIX_BLEND_SETUP, SP_MIX_DIRECTION_IN);
            spSkeleton_updateWorldTransform(sk, SP_PHYSICS_UPDATE);
            for i in 0..(*sk).slotsCount as usize {
                let slot = *(*sk).slots.add(i);
                let at = (*slot).attachment;
                if at.is_null() || (*(*slot).bone).active == 0 { continue; }
                let n = match (*at).type_0 {
                    SP_ATTACHMENT_REGION => { spRegionAttachment_computeWorldVertices(at as *mut spRegionAttachment, slot, v.as_mut_ptr(), 0, 2); 8 }
                    SP_ATTACHMENT_MESH | SP_ATTACHMENT_LINKED_MESH => {
                        let va = at as *mut spVertexAttachment;
                        let n = (*va).worldVerticesLength as usize;
                        if v.len() < n { v.resize(n, 0.0); }
                        spVertexAttachment_computeWorldVertices(va, slot, 0, n as i32, v.as_mut_ptr(), 0, 2);
                        n
                    }
                    _ => 0,
                };
                for p in v[..n].as_chunks::<2>().0 { x0 = x0.min(p[0]); y0 = y0.min(p[1]); x1 = x1.max(p[0]); y1 = y1.max(p[1]); }
            }
        }
        (x0 < x1).then_some([x0, y0, x1 - x0, y1 - y0])
    }
}

impl Drop for Rig {
    fn drop(&mut self) { unsafe { spSkeleton_dispose(self.probe) } }
}

/// From the rig data: poses that draw their own eyes, the arm/hand slots, and the arm skin lent to the pajamas.
unsafe fn rig_tables(d: *mut spSkeletonData) -> (HashSet<String>, Vec<usize>, Skin, HashSet<String>) {
    let slot_name = |i: usize| unsafe { CStr::from_ptr((**(*d).slots.add(i)).name).to_string_lossy().into_owned() };
    let eye = |n: &str| n.starts_with("Leye_") || n.starts_with("Reye_") || n.contains("eyelid");
    let mut own = HashSet::new();
    let mut audio = HashSet::new();
    for a in 0..(*d).animationsCount as usize {
        let an = *(*d).animations.add(a);
        let name = CStr::from_ptr((*an).name).to_string_lossy().into_owned();
        if name.starts_with("emoji_") || name.starts_with("talk_") { continue; }
        let tl = (*an).timelines;
        let keyed = (0..(*tl).size as usize).any(|i| {
            let t = *(*tl).items.add(i);
            (*t).type_0 == SP_TIMELINE_ATTACHMENT && eye(&slot_name((*t.cast::<spAttachmentTimeline>()).slotIndex as usize))
        });
        let sounds = (0..(*tl).size as usize).any(|i| {
            let t = *(*tl).items.add(i);
            if (*t).type_0 != SP_TIMELINE_EVENT { return false; }
            let et = t.cast::<spEventTimeline>();
            (0..(*t).frameCount as usize).any(|k| { let ev = *(*et).events.add(k); !ev.is_null() && !(*(*ev).data).audioPath.is_null() && *(*(*ev).data).audioPath != 0 })
        });
        if sounds { audio.insert(name.clone()); }
        if keyed { own.insert(name); }
    }
    let arms = (0..(*d).slotsCount as usize).filter(|&i| { let n = slot_name(i).to_lowercase(); n.contains("arm") || n.contains("hand") }).collect();
    let lend = Skin::new("lilith/pajamas_arms");
    let cas = spSkeletonData_findSkin(d, c"default/casual".as_ptr());
    if !cas.is_null() {
        for n in ["front_Rarm_c", "front_Rarm_c2"] {
            let cn = CString::new(n).unwrap();
            let sl = spSkeletonData_findSlot(d, cn.as_ptr());
            if sl.is_null() { continue; }
            let at = spSkin_getAttachment(cas, (*sl).index, cn.as_ptr());
            if !at.is_null() { spSkin_setAttachment(lend.c_ptr(), (*sl).index, cn.as_ptr(), at); }
        }
    }
    (own, arms, lend, audio)
}

/// The rig's audio events use the game's Chinese clip names; the extracted clips have English names (life.js EVT_CLIP).
const EVT_CLIP: &[(&str, &str)] = &[("2.低头偷笑", "ShyGiggle"), ("4.嘟嘴", "Pout"), ("5.还没完全醒", "HalfAwake"), ("6.假装板着脸，马上笑了", "SternSmile"),
    ("7.假装哭腔", "FakeCry"), ("8.假装生气", "FakeAngry"), ("9.假装委屈", "FakeWronged"), ("10.撅嘴", "Pucker"), ("12.看看空空的手", "EmptyHands"),
    ("13.懒洋洋地挥手", "LazyWave"), ("31.打哈欠，然后突然精神", "PerkYawn"), ("32.打了个小哈欠", "SmallYawn"), ("34.打哈气", "Yawn"),
    ("35.伸懒腰", "stand_casual_stretch"), ("35.伸懒腰（睡衣版）", "stand_pajamas_stretch"), ("36.傲娇扭头", "Tsundere"), ("37.晃腿（坐窗口）", "ShakeLeg"),
    ("38.看向左右侧（坐窗口）", "Turnhead"), ("41.四处张望", "LookAround"), ("43.歪头疑惑", "Confuse"), ("46.手点脸，思考", "Think"),
    ("Snap(响指)", "Snap"), ("Snap(消失)", "Vanish")];
/// Clips the rig doesn't trigger itself: played when the animation starts (life.js ANIM_CLIP).
const ANIM_CLIP: &[(&str, &str)] = &[("stand_casual_falling", "Falling"), ("stand_pajamas_falling", "Falling"), ("stand_casual_falled", "Falled"),
    ("stand_pajamas_falled", "Falled"), ("stand_casual_sneeze_tiny", "SneezeTiny"), ("left_casual_walkend", "WalkEnd"), ("right_casual_walkend", "WalkEnd")];

fn attachment_pages(a: &rusty_spine::Attachment, out: &mut std::collections::BTreeSet<usize>) {
    use rusty_spine::c::{spAtlasRegion, spTextureRegion};
    let (region, seq): (*mut spTextureRegion, _) = unsafe {
        if let Some(m) = a.as_mesh() { ((*m.c_ptr()).region, (*m.c_ptr()).sequence) }
        else if let Some(r) = a.as_region() { ((*r.c_ptr()).region, (*r.c_ptr()).sequence) }
        else { return }
    };
    let mut add = |r: *mut spTextureRegion| unsafe {
        if r.is_null() { return; }
        let page = (*r.cast::<spAtlasRegion>()).page;   // AtlasAttachmentLoader: the texture region is an atlas region
        if !page.is_null() && !(*page).rendererObject.is_null() { out.insert(*((*page).rendererObject as *const usize)); }
    };
    add(region);
    if !seq.is_null() { unsafe {
        let arr = (*seq).regions;
        if !arr.is_null() { for i in 0..(*arr).size as usize { add(*(*arr).items.add(i)); } }
    } }
}

/// Is a world-space point on an opaque part of her? Triangle test, then the page's alpha mask.
pub fn hit(rs: &[SkeletonCombinedRenderable], pages: &[Option<Page>], px: f32, py: f32) -> bool {
    for r in rs.iter().rev() {
        let Some(obj) = r.attachment_renderer_object else { continue };
        let Some(Some(page)) = pages.get(unsafe { *(obj as *const usize) }) else { continue };
        for t in r.indices.as_chunks::<3>().0 {
            let [a, b, c] = [t[0] as usize, t[1] as usize, t[2] as usize];
            let (p0, p1, p2) = (r.vertices[a], r.vertices[b], r.vertices[c]);
            let d = (p1[1] - p2[1]) * (p0[0] - p2[0]) + (p2[0] - p1[0]) * (p0[1] - p2[1]);
            if d.abs() < 1e-6 { continue; }
            let l0 = ((p1[1] - p2[1]) * (px - p2[0]) + (p2[0] - p1[0]) * (py - p2[1])) / d;
            let l1 = ((p2[1] - p0[1]) * (px - p2[0]) + (p0[0] - p2[0]) * (py - p2[1])) / d;
            let l2 = 1.0 - l0 - l1;
            if l0 < 0.0 || l1 < 0.0 || l2 < 0.0 { continue; }
            let u = l0 * r.uvs[a][0] + l1 * r.uvs[b][0] + l2 * r.uvs[c][0];
            let v = l0 * r.uvs[a][1] + l1 * r.uvs[b][1] + l2 * r.uvs[c][1];
            if page.alpha_at(u, v) > 24 { return true; }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_is_exact_box_filter() {
        let src = [255u8, 255, 255, 255, 0, 0, 0, 0, 255, 255, 255, 255, 0, 0, 0, 0];   // 2x2: one column opaque
        let (o, w, h) = super::half(&src, 2, 2);
        assert_eq!((w, h, o), (1, 1, vec![128, 128, 128, 128]));
    }

    #[test]
    fn texture_scale_matches_pet_js() {
        // 608 px window: zoom = 4627*1.3*1.04/608 = 10.29 -> 2/zoom = 0.194 -> 2^-2
        assert_eq!(texture_scale(608.0, 0), 0.25);
        assert_eq!(texture_scale(608.0, 1), 0.5);
        assert_eq!(texture_scale(608.0, -1), 0.125);
        assert_eq!(texture_scale(100_000.0, 0), 1.0);
        assert_eq!(texture_scale(10.0, -1), 1.0 / 16.0);
    }

    #[test]
    fn decode_box_filters_premultiplied() {
        let dir = std::env::temp_dir().join(format!("lilith-png-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("t.png");
        // 4x2 RGBA: left 2x2 opaque white, right 2x2 transparent
        let px: Vec<u8> = (0..8).flat_map(|i| if i % 4 < 2 { [255, 255, 255, 255] } else { [0, 0, 0, 0] }).collect();
        let mut e = png::Encoder::new(std::fs::File::create(&p).unwrap(), 4, 2);
        e.set_color(png::ColorType::Rgba);
        e.write_header().unwrap().write_image_data(&px).unwrap();
        let page = decode_scaled(&p, 1).unwrap();
        assert_eq!((page.w, page.h), (2, 1));
        assert_eq!(page.rgba.as_deref().unwrap(), &[255, 255, 255, 255, 0, 0, 0, 0]);
        assert_eq!(page.alpha_at(0.1, 0.5), 255);
        let bc = super::to_bc3(page.rgba.as_deref().unwrap(), page.w, page.h);
        assert_eq!((bc.w, bc.h, bc.uv_scale), (4, 4, [0.5, 0.25]));
        assert_eq!(bc.levels.iter().map(Vec::len).collect::<Vec<_>>(), [16, 16, 16], "4x4, 2x2, 1x1: one 16-byte block each");
        let mut back = vec![0u8; 64];
        texpresso::Format::Bc3.decompress(&bc.levels[0], 4, 4, &mut back);
        assert_eq!(&back[..8], &[255, 255, 255, 255, 0, 0, 0, 0], "opaque white then transparent survive BC3");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
mod real_assets {
    /// LILITH_RIP=<rip folder> cargo test -p lilith-app real_rig -- --ignored (needs the player's own extracted files)
    #[test]
    #[ignore]
    fn real_rig() {
        let rip = std::path::PathBuf::from(std::env::var("LILITH_RIP").expect("LILITH_RIP"));
        let mut rig = super::Rig::load(&rip, 1.0 / 16.0).unwrap();
        for i in 0..300 {
            if i % 100 == 0 { rig.play(rig.outfit.greet, false); }
            rig.physics_translate(3.0, -2.0, 10.0);
            rig.update(1.0 / 60.0);
            let rs = rig.renderables();
            assert!(!rs.is_empty());
            let _ = super::hit(&rs, &rig.pages, 0.0, 2000.0);
        }
        let (zoom, ..) = rig.camera(600.0, 800.0);
        let loaded = rig.pages.iter().filter(|p| p.is_some()).count();

        for n in rig.data.skins().map(|s| s.name().to_owned()).collect::<Vec<_>>() {
            let sk = rig.data.find_skin(&n).unwrap();
            let mut set = std::collections::BTreeSet::new();
            for e in sk.attachments() { super::attachment_pages(&e.attachment, &mut set); }
            eprintln!("skin {n}: {} attachments, pages {:?}", sk.attachments().len(), set);
        }
        eprintln!("casual pages: {loaded}/{}, pajamas: {}", rig.pages.len(), rig.pages_for(&super::PAJAMAS).len());
        assert!(zoom > 1.0);
    }
}
