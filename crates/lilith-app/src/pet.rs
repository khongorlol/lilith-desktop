//! pet.js behaviour on top of the rig: idle actions, clicks and hit areas, head pats, looking at you, outfit changes
//! (tray and clock clothes), the falling/landing poses, and her life behaviours (life.js / alive.js).
use crate::rig::{self, Outfit, Rig, CASUAL, PAJAMAS, T_BODY, T_FACE};
use crate::talk::{self, Said, Talk};
use lilith_life::dialogue::{action_anim, Clock};
use lilith_life::i18n;
use lilith_life::lines::Filter;
use lilith_life::mood::{Poke, SULK_MS};
use regex::Regex;
use std::sync::OnceLock;

const T_MOUTH: usize = 2;
/// life.js PERIOD_LINES and period(): what time of day it is for her lines.
fn period(h: u32) -> &'static str { if (5..11).contains(&h) { "morning" } else if (11..17).contains(&h) { "day" } else if (17..22).contains(&h) { "evening" } else { "night" } }
fn period_re(p: &str) -> Option<&'static Regex> {
    static R: OnceLock<[Regex; 3]> = OnceLock::new();
    let r = R.get_or_init(|| [Regex::new(r"(?i)\bmorning\b|woke|wake").unwrap(), Regex::new("(?i)evening|tonight|dinner|sunset").unwrap(), Regex::new("(?i)night|sleep|bed|dream|late").unwrap()]);
    match p { "morning" => Some(&r[0]), "evening" => Some(&r[1]), "night" => Some(&r[2]), _ => None }
}
const IDLE_BIAS_MORNING: &[&str] = &["stand_casual_stretch", "stand_casual_small_yawn", "stand_casual_perk_yawn", "stand_casual_rub_eyes", "stand_casual_half_awake"];
const IDLE_BIAS_EVENING: &[&str] = &["stand_casual_drowsy", "stand_casual_yawn", "stand_casual_rub_face"];
const IDLE_BIAS_NIGHT: &[&str] = &["stand_pajamas_yawn", "stand_pajamas_drowsy_slump", "stand_pajamas_stretch"];


/// Where the window and camera are this frame, to map screen pixels <-> skeleton world units.
#[derive(Clone, Copy)]
pub struct View { pub x: i32, pub y: i32, pub w: f64, pub h: f64, pub zoom: f64, pub cx: f64, pub cy: f64, pub dpi: f64 }
impl View {
    /// World point -> screen pixel (pet.js X()/Y()).
    pub fn to_screen(self, (wx, wy): (f64, f64)) -> (f64, f64) {
        (self.x as f64 + self.w / 2.0 + (wx - self.cx) / self.zoom, self.y as f64 + self.h / 2.0 - (wy - self.cy) / self.zoom)
    }
}

pub enum Input { Down(i32, i32), Up, Outfit(&'static str), Sys(&'static str), Card(String) }

#[path = "opening.rs"]
pub mod opening;
#[path = "demo.rs"]
pub mod demo;

/// What the window side has to do after a tick.
#[derive(Debug, PartialEq)]
pub enum Act { None, StartDrag { grab: (i32, i32) } }

enum Then { Idle, Changed, WalkEnd(i32), EndChair, Snap, WokeUp, SatUp, LieUp, Prop, SitDown, Sway }

/// Spotify's now playing (music.rs fills it on Windows).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Song { pub playing: bool, pub title: String, pub artist: String }

/// life.js activity: her chair (sofa) and her bed, each framed in a resized window.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Activity { Chair, Sleep, Waking, Sit, Lie, Standing, Music }
const SOFA: &[&str] = &["stand_casual_to_sofa", "sit_casual_sofa_idle", "sit_casual_sofa_doubt", "sit_casual_get_off_sofa"];
// The bed poses rest above the standing toe line: the frame is cut at the bed's bottom so it sits on the floor.
const SLEEP: &[&str] = &["sleep_pajamas_lie_down", "sleep_pajamas_idle", "sleep_pajamas_mumble", "sleep_pajamas_rub_eyes", "sleep_pajamas_snap",
    "sleep_pajamas_lie_down_bare", "sleep_pajamas_idle_bare", "sleep_pajamas_twitch_bare", "sleep_pajamas_rub_eyes_bare", "sleep_pajamas_take_blanket", "sleep_pajamas_cover_blanket"];
const SLEEP_S: f64 = 30.0 * 60.0;   // left alone she sleeps 30 min; clicks don't wake her, a drag does

const WALK_SPEED: f64 = 2550.0;   // skeleton units / s, measured from left_casual_walk root motion

struct Down { x: i32, y: i32, head: f64, patted: bool, grab: (i32, i32) }

const SHOW_TALK: &[&str] = &["show_02", "show_04", "show_05", "show_06", "show_07", "show_08", "show_09", "show_010", "show_012", "show_013"];
const PILLOW_S: f64 = 30.0 * 60.0;
const LOOK_S: f64 = 6.0;
const NO_LOOK: &[&str] = &["turnhead", "look_around", "screen_peek", "_walk", "peek", "hide", "sleep_", "lie_", "falling", "falled", "_snap",
    "to_sofa", "get_off", "sit_down", "music", "_back", "stand_up"];
const NO_LOOK_PREFIX: &[&str] = &["left_", "right_", "show_"];

pub struct Pet {
    busy: bool,
    then: Option<(usize, Then)>,
    idle_timer: f64,
    down: Option<Down>,
    pub dragging: bool,
    falling: bool,
    patting: bool,
    t: f64,                   // seconds since start (pet.js performance.now)
    last_click: f64,
    look: (f64, f64),         // eased head turn
    look_from: f64,
    look_until: f64,
    next_glance: f64,
    cursor: (i32, i32),
    cursor_at: f64,
    pillow_until: f64,
    change_to: Option<&'static Outfit>,
    change_at: f64,
    worn_by_clock: Option<&'static str>,
    pub day_cycle: bool,
    pub clock_clothes: bool,
    pub adult: bool,          // the teasing hit areas never for minors (profile age < 18)
    rng: u64,
    pub talk: Talk,
    sulking: bool,
    period: Option<&'static str>,
    dozing: bool,               // asleep on her feet (away an hour)
    away_since: Option<i64>,    // ms
    locked: bool,
    night: lilith_life::mood::Night,
    pending: Vec<(f64, Later)>, // pet.js setTimeouts
    back_turned: bool,          // a private window is in front (pet.js activity 'back')
    pub tucked: bool,           // peeking from a screen edge: no idle, chatter or reactions
    pub perched: bool,          // standing on a window's title bar (no walks there)
    walk: Option<(i32, f64, f64)>,   // (direction, seconds left, sub-pixel carry)
    /// Physical px the window should move this frame (walk root motion); win.rs takes it.
    pub walk_step: i32,
    last_tool_bubble: f64,
    claude_over: String,        // day keys: the late-work lines once a day each
    claude_late: String,
    streamed: String,           // the Ollama reply so far
    day_q: Vec<(lilith_core::day::DayEvent, f64)>,   // your day (day.js), waiting for a good moment
    day_talk_at: f64,
    day_check_at: f64,
    pub activity: Option<Activity>,
    act_at: f64,                // chair: when she gets up; sleep: when she wakes by herself
    act_check: f64,             // sleep: next quiet movement (every 25 s)
    sleep_hello: f64,           // sleep: her "Sleep" line 5 s after lying down
    disturbs: u32,
    last_disturb: f64,
    /// rig.frame changed: win.rs resizes the window (and poofs).
    pub frame_dirty: bool,
    last_touch: f64,            // last click on her (life.js lastInteraction)
    /// Skeleton units the window should drop under her (sitting / lying on an edge); Some(0) = back. win.rs takes it
    /// and answers with sit_moved.
    pub sit_req: Option<f32>,
    lie_hello: f64,
    lie_sunk: bool,
    setup: Option<Box<opening::SetupRun>>,
    /// The first-run card under her (win.rs shows it; Input::Card answers), and a request to close it.
    pub card: Option<opening::CardReq>,
    pub card_close: bool,
    /// A finished profile for win.rs to save (settings "profile").
    pub profile_out: Option<serde_json::Value>,
    props_q: Vec<&'static str>,   // the prop routine's poses still to come (reversed)
    snack_day: String,
    /// Your birthday 'MM-DD' (profile) and the first-start time (settings "since", ms) for the milestones.
    pub birthday: Option<String>,
    pub since_ms: i64,
    milestone_at: f64,
    /// Spotify (music.rs): playing now, and Listen along (comments on your songs in her own lines).
    pub music_on: bool,
    pub listen: bool,
    /// The right-click bar is open: she holds still under it (pet.js idle waits while #bar shows).
    pub bar_open: bool,
    /// Claude's last full Drive reply: a click on her bubble shows it (claude.finished).
    pub claude_reply: String,
    /// "Lilith~?" from the chat box: her talk menu follows once she's said it (pet.js openChat).
    menu_after_call: bool,
    /// Languages she has lines for (tag, name), for setup's language step; the pick comes back in lang_out.
    pub langs: Vec<(String, String)>,
    pub lang_out: Option<String>,
    pub demo: Option<demo::Demo>,
    pub tuck_req: Option<bool>,   // the demo hides / brings her back (win.rs runs the tuck)
    pub drop_req: bool,   // the demo lifts her and lets go (win.rs: up 35 % of the screen, then gravity)
    music_talk_at: f64,
    last_song: String,
}

const SONG_LINES: &[i64] = &[2051330, 2051331, 2051332];            // "Now playing “{song}”~"
const MUSIC_START: &[i64] = &[2051295, 2051296, 2051333, 2051294];  // "Oh my, you're listening to someone else's songs~"

const MILESTONES: &[i64] = &[7, 30, 50, 100, 200, 300, 500, 730, 1000];

enum Later { Comeback(i64), AfternoonNap(i64), Act(u8), Pout }

impl Pet {
    pub fn new(seed: u64, talk: Talk) -> Pet {
        Pet { busy: false, then: None, idle_timer: 20.0, down: None, dragging: false, falling: false, patting: false, t: 0.0, last_click: -1.0,
            look: (0.0, 0.0), look_from: 0.0, look_until: 0.0, next_glance: 20.0, cursor: (0, 0), cursor_at: 0.0, pillow_until: -1.0,
            change_to: None, change_at: 0.0, worn_by_clock: None, day_cycle: true, clock_clothes: true, adult: true, rng: seed | 1,
            talk, sulking: false, period: None, dozing: false, away_since: None, locked: false, night: Default::default(), pending: vec![], back_turned: false, tucked: false, perched: false, walk: None, walk_step: 0, last_tool_bubble: -10.0, claude_over: String::new(), claude_late: String::new(), streamed: String::new(), day_q: vec![], day_talk_at: -1e9, day_check_at: 60.0, activity: None, act_at: 0.0, act_check: 0.0, sleep_hello: -1.0, disturbs: 0, last_disturb: -10.0, frame_dirty: false, last_touch: 0.0, sit_req: None, lie_hello: -1.0, lie_sunk: false, setup: None, card: None, card_close: false, profile_out: None, props_q: vec![], snack_day: String::new(), birthday: None, since_ms: 0, milestone_at: 20.0, music_on: false, listen: false, bar_open: false, claude_reply: String::new(), menu_after_call: false, langs: vec![], lang_out: None, demo: None, tuck_req: None, drop_req: false, music_talk_at: -1e9, last_song: String::new() }
    }

    fn rand(&mut self) -> f64 {   // xorshift64*: idle variety only, no crypto
        self.rng ^= self.rng >> 12; self.rng ^= self.rng << 25; self.rng ^= self.rng >> 27;
        (self.rng.wrapping_mul(0x2545F4914F6CDD1D) >> 11) as f64 / (1u64 << 53) as f64
    }
    fn pick<'a>(&mut self, a: &[&'a str]) -> &'a str { a[(self.rand() * a.len() as f64) as usize % a.len()] }

    pub fn idle(&mut self, rig: &mut Rig) {
        self.busy = false;
        self.then = None;
        rig.idle();
        self.idle_timer = if self.music_on { 1.5 + self.rand() * 2.0 } else { 20.0 + self.rand() * 25.0 };   // back to swaying soon while Spotify plays
    }

    /// A spoken node's expression and action (dialogue.js runNode/doAction), plus her talking mouth.
    fn apply(&mut self, rig: &mut Rig, said: Option<Said>) -> bool {
        let Some(said) = said else { return false };
        if self.tucked { return false; }   // shortcut: tucked she stays quiet here; direct say_line paths (night nag) can still speak
        if rig.has("talk_happy_short") {
            let _ = rig.ctl.animation_state.set_animation_by_name(T_MOUTH, "talk_happy_short", false);
            rig.ctl.animation_state.add_empty_animation(T_MOUTH, 0.2, 0.0);
        }
        if !said.emo.is_empty() && !self.busy && !self.sulking && rig.face_free() && rig.has(&said.emo) {
            let _ = rig.ctl.animation_state.set_animation_by_name(T_FACE, &said.emo, false);
            rig.ctl.animation_state.add_empty_animation(T_FACE, 0.3, 0.0);
        }
        if let Some(a) = said.act {
            if !self.busy && !self.dragging && !self.sulking {
                let pj = std::ptr::eq(rig.outfit, &PAJAMAS);
                if let Some(anim) = action_anim(a, pj, |n| rig.has(n)) { self.play(rig, &anim); }
            }
        }
        true
    }

    fn say(&mut self, rig: &mut Rig, trig: &str) -> bool {
        let s = self.talk.fire(trig, None, false);
        self.apply(rig, s) || self.talk.say_line(Filter::Any)
    }

    /// Start-up greeting (life.js greet): the game's EnterGame / Weekend / Birthday nodes, else a greeting line.
    pub fn greet(&mut self, rig: &mut Rig) {
        let c = Clock::now();
        if (6..9).contains(&c.hour) && self.talk.mem.str("morning") != c.date_key() {
            let s = self.talk.fire("TimeMorning", None, false);
            if self.apply(rig, s) { self.talk.mem.set_str("morning", c.date_key()); return; }
        }
        if self.birthday.as_deref() == Some(format!("{:02}-{:02}", c.month, c.day).as_str()) {   // cake, confetti and a gift
            self.birthday_party(rig);
            let s = self.talk.fire("Birthday", None, false);
            if self.apply(rig, s.map(|s| Said { act: None, ..s })) { return; }
        }
        if [0, 6].contains(&c.weekday) && self.rand() < 0.4 { let s = self.talk.fire("Weekend", None, false); if self.apply(rig, s) { return; } }
        let s = self.talk.fire(if self.talk.song.is_some() { "EnterGameListeningMusic" } else { "EnterGame" }, None, false);
        if self.apply(rig, s) { return; }
        if !self.talk.say_line(Filter::Ids(talk::GREET_IDS)) { self.talk.hello_clip(); }
    }

    pub fn play(&mut self, rig: &mut Rig, anim: &str) {
        // pet.js play: a standing action while she sits, lies or is in her chair / bed pulled her out of the pose
        // half-broken. Sitting or lying she fidgets where she is instead; in the chair, bed or getting up, nothing.
        if anim.starts_with("stand_") {
            match self.activity {
                Some(Activity::Sit) => return Self::fidget(rig, "sit_casual_shake_leg", "sit_casual_idle"),
                Some(Activity::Lie) => { if rig.current(T_BODY).is_some_and(|c| c.1 == "lie_pajamas_idle") { Self::fidget(rig, "lie_pajamas_shake_leg", "lie_pajamas_idle"); } return; }
                Some(Activity::Chair | Activity::Sleep | Activity::Waking | Activity::Standing) => return,
                _ => {}
            }
        }
        if let Some(e) = rig.play(anim, false) { self.busy = true; self.then = Some((e, Then::Idle)); }
    }

    /// Pajamas while it's 21:00-08:00 (life.js clockOutfit).
    pub fn clock_outfit(hour: u32) -> &'static Outfit { if !(8..21).contains(&hour) { &PAJAMAS } else { &CASUAL } }

    /// life.js followClockOutfit: only when the 08:00 / 21:00 boundary is crossed (or at start), so a tray pick holds.
    pub fn check_clock(&mut self, rig: &mut Rig, hour: u32) {
        if !self.day_cycle || !self.clock_clothes || self.dragging { return; }
        let want = Self::clock_outfit(hour);
        if self.worn_by_clock == Some(want.name) { return; }
        let first = self.worn_by_clock.is_none();
        self.worn_by_clock = Some(want.name);
        if std::ptr::eq(want, rig.outfit) { return; }
        if first { rig.apply_outfit(want); self.idle(rig); } else { self.change_outfit(rig, want); }
    }

    /// pet.js changeOutfit: she snaps her fingers, vanishes and comes back in the other clothes. The last pick wins.
    pub fn change_outfit(&mut self, rig: &mut Rig, o: &'static Outfit) {
        if self.change_to.is_some() { self.change_to = Some(o); return; }
        if std::ptr::eq(o, rig.outfit) { return; }
        self.end_activity(rig);
        self.change_to = Some(o);
        self.busy = true;
        self.then = None;
        rig.ctl.animation_state.set_empty_animation(T_FACE, 0.2);
        let _ = rig.ctl.animation_state.set_animation_by_name(T_BODY, rig.outfit.idle, true);
        let s = self.talk.fire("ChangeToPajamas", None, true);   // node 845001 "I'm off to go change~" (the game uses it both ways)
        let said = s.is_some();
        self.apply(rig, s);
        self.change_at = self.t + if said { 2.2 } else { 0.0 };
    }

    fn finish_change(&mut self, rig: &mut Rig, quiet: bool) {
        let Some(n) = self.change_to.take() else { return };
        if !std::ptr::eq(n, rig.outfit) { rig.apply_outfit(n); }
        if quiet { return; }
        if std::ptr::eq(n, rig.outfit) && rig.has(n.greet) { self.play(rig, n.greet); } else { self.idle(rig); }
        if let Some((e, _)) = rig.current(T_BODY) { rig.set_mix_duration(e, 0.0); }   // invisible after the snap: no blend from it
    }

    /// Radius in px when (x, y) is on her head (between the head bone and the top of her headdress), else 0.
    fn head_hit(&self, rig: &Rig, v: &View, x: i32, y: i32) -> f64 {
        if self.activity.is_some() { return 0.0; }
        let (Some(h), Some(t)) = (rig.bone("front_head"), rig.bone("front_headdress_0")) else { return 0.0 };
        let (h, t) = (v.to_screen(h), v.to_screen(t));
        let (cx, cy) = ((h.0 + t.0) / 2.0, (h.1 + t.1) / 2.0);
        let r = (t.0 - h.0).hypot(t.1 - h.1) * 0.9;
        if (x as f64 - cx).hypot(y as f64 - cy) < r { r } else { 0.0 }
    }

    /// The game's CharacterHitArea for a click (pet.js hitArea).
    pub fn hit_area(&self, rig: &Rig, v: &View, x: i32, y: i32) -> &'static str {
        let p = |n: &str| rig.bone(n).map(|b| v.to_screen(b));
        let (Some(face), Some(neck), Some(waist), Some(knee)) = (p("front_face"), p("front_neck"), p("front_body_b"), p("front_Lleg_1")) else { return "TouchBody" };
        let (x, y) = (x as f64, y as f64);
        let r = (waist.1 - neck.1).abs() * 0.45;   // about a hand at her current size
        if [p("front_Lhand"), p("front_Rhand")].iter().flatten().any(|h| (x - h.0).hypot(y - h.1) < r) { return "TouchHand"; }
        if y < neck.1 + r * 0.2 && (x - face.0).hypot(y - face.1) < r * 1.4 { return "TouchFace"; }
        if y < waist.1 && (x - neck.0).abs() < r * 1.6 { return if self.adult { "TouchChest" } else { "TouchBody" }; }
        if y < waist.1 + (knee.1 - waist.1) * 0.75 { return if self.adult { "TouchSkirt" } else { "TouchBody" }; }
        "TouchLeg"
    }

    fn look_at_you(&mut self, delay: f64) { self.look_from = self.t + delay; self.look_until = self.look_from + LOOK_S; }

    fn start_pat(&mut self, rig: &mut Rig) {
        if self.patting || self.down.as_ref().is_some_and(|d| d.patted) { return; }
        if self.sulking {   // sulking: one rub counts once toward making up
            if let Some(d) = self.down.as_mut() { d.patted = true; }
            self.sulk_click(rig, true);
            return;
        }
        self.talk.mood.pat(Clock::now().ms);
        self.patting = true;
        if let Some(d) = self.down.as_mut() { d.patted = true; }
        let s = self.talk.fire("TouchHead", None, false);
        if !self.apply(rig, s) && !self.talk.say_line(Filter::Ids(talk::HEADPAT_LINES)) { self.talk.say_line(Filter::Any); }
        let a = rig.outfit.rub_head;
        self.play(rig, a);
        rig.pat = rig.current(T_BODY).map(|(e, _)| e);
    }
    fn stop_pat(&mut self, rig: &mut Rig) {
        if !self.patting { return; }
        self.patting = false;
        rig.pat = None;   // the loop lets go: rub_head plays its ending, then idle
        self.look_at_you(3.0);
    }

    pub fn input(&mut self, rig: &mut Rig, v: &View, ev: Input) {
        if self.setup.is_some() && matches!(ev, Input::Down(..) | Input::Up | Input::Outfit(_)) { return; }   // the performance runs to its end
        match ev {
            Input::Card(a) => { if a == "cancel" { self.cancel_setup(rig) } else { self.card_answer(rig, &a) } }
            Input::Down(x, y) => {
                self.last_touch = self.t;
                let head = if self.falling { 0.0 } else { self.head_hit(rig, v, x, y) };
                self.down = Some(Down { x, y, head, patted: false, grab: (x - v.x, y - v.y) });
            }
            Input::Up => {
                let Some(d) = self.down.take() else { return };
                self.talk.dismiss();
                if !self.dragging { self.look_at_you(2.5); }
                if self.patting { self.stop_pat(rig); }
                if self.dragging { self.dragging = false; self.falling = true; return; }   // keeps the falling loop until landed()
                if d.patted { return; }
                if self.walk.is_some() { self.stop_walk(rig); return; }
                match self.activity {
                    Some(Activity::Chair) => {
                        let _ = rig.ctl.animation_state.set_animation_by_name(T_BODY, "sit_casual_sofa_doubt", false);
                        let _ = rig.ctl.animation_state.add_animation_by_name(T_BODY, "sit_casual_sofa_idle", true, 0.0);
                        self.say(rig, "TouchBody");
                        return;
                    }
                    Some(Activity::Sleep) => { self.disturb(rig); return; }
                    Some(Activity::Waking | Activity::Standing) => return,
                    Some(Activity::Sit | Activity::Lie) => {   // on the edge she stays put and talks from there
                        let area = self.hit_area(rig, v, d.x, d.y);
                        let s = self.talk.fire(area, None, false);
                        if !self.apply(rig, s.map(|s| Said { act: None, ..s })) { self.talk.say_line(Filter::Any); }
                        return;
                    }
                    None | Some(Activity::Music) => {}
                }
                if d.head > 0.0 { self.down = Some(d); self.start_pat(rig); self.down = None; self.stop_pat(rig); return; }   // a click on her head: one pat
                if self.dozing { let a = self.away_since.map_or(0, |a| Clock::now().ms - a); self.back(rig, a.max(0)); return; }
                if self.sulking { let head = d.head > 0.0 || ((d.y - v.y) as f64) < v.h * 0.35; self.sulk_click(rig, head); return; }
                let area = self.hit_area(rig, v, d.x, d.y);
                let dbl = self.t - self.last_click < 0.38;
                self.last_click = self.t;
                match self.talk.mood.poke(Clock::now().ms) {
                    Poke::Sulk => { self.sulk(rig, SULK_MS, true); return; }
                    Poke::Warn => {
                        let a = if std::ptr::eq(rig.outfit, &CASUAL) { "stand_casual_fake_angry" } else { "stand_pajamas_tsundere" };
                        self.play(rig, a);
                        self.talk.say_line(Filter::Ids(talk::POKE_WARN));
                        return;
                    }
                    Poke::Fine => {}
                }
                if dbl { let s = self.talk.fire("DoubleClick", None, false); if self.apply(rig, s) { return; } }
                let s = self.talk.fire(area, None, false);
                if self.apply(rig, s) { return; }
                let a = self.pick(rig.outfit.actions);
                self.play(rig, a);
                self.say(rig, "TouchBody");
            }
            Input::Outfit(name) => { let o = rig::outfit(name); self.change_outfit(rig, o); }
            Input::Sys(ev) => self.sys_event(rig, ev),
        }
    }

    /// The drag ended in the air: falling loop (pet.js onPerchLost/dragEnd); on the floor already: nothing to do.
    /// perched: dropped straight onto a window's title bar (no fall).
    pub fn fall_start(&mut self, rig: &mut Rig, in_air: bool, perched: bool) {
        if in_air && rig.has(rig.outfit.falling) {
            rig.ctl.animation_state.set_empty_animation(T_FACE, 0.1);
            let _ = rig.ctl.animation_state.set_animation_by_name(T_BODY, rig.outfit.falling, true);
            self.busy = true;
            self.falling = true;
        } else {
            self.landed(rig, perched);
        }
    }

    /// pet.js onLanded: on a window she sits (pajamas: lies) on its edge right after landing.
    pub fn landed(&mut self, rig: &mut Rig, perched: bool) {
        self.falling = false;
        self.perched = perched;
        let falled = rig.outfit.falled;
        match rig.play(falled, false) {
            Some(e) => { self.busy = true; self.then = Some((e, if perched { Then::SitDown } else { Then::Idle })); }
            None if perched => self.sit_or_lie(rig),
            None => self.idle(rig),
        }
    }

    /// pet.js onClaudeEvent: a Claude Code hook event (already slimmed by the receiver).
    /// After a resize: the game's Grow / Shrink / MaxSize reaction (dialogue.js urlEv), not during a demo.
    pub fn size_said(&mut self, rig: &mut Rig, trig: &str) {
        if self.demo_on() || self.tucked { return; }
        let s = self.talk.fire(trig, None, false);
        self.apply(rig, s);
    }

    pub fn on_claude(&mut self, rig: &mut Rig, evt: &serde_json::Value) {
        if self.dragging || self.tucked || self.setup.is_some() { return; }
        let ev = evt["hook_event_name"].as_str().unwrap_or("");
        let t = &evt["tool_input"];
        if ev != "PreToolUse" {   // Claude needs her: stop walking / wake up (asleep she stays in bed)
            if self.walk.take().is_some() { self.walk_step = 0; }
            if self.activity == Some(Activity::Chair) { self.end_activity(rig); self.idle(rig); }   // seated / asleep she stays (pet.js seated)
            self.dozing = false;
            if self.back_turned { self.back_turned = false; self.busy = false; }
        }
        let pj = std::ptr::eq(rig.outfit, &PAJAMAS) as usize;
        let seated = matches!(self.activity, Some(Activity::Sleep | Activity::Waking | Activity::Sit | Activity::Lie | Activity::Standing));   // she talks from there
        let anim_for = move |k: &str| if seated { None } else { rig::CLAUDE_ANIM.iter().find(|(e, _)| *e == k).map(|(_, a)| a[pj]) };
        let c = Clock::now();
        self.talk.mem.note_late_work(&c);
        // the game noticing you code: late (21-24 h) = Overtime, after midnight = stay-up talk, once a day each
        let day = c.date_key();
        if ev == "UserPromptSubmit" && c.hour >= 21 && self.claude_over != day && self.rand() < 0.5 { self.claude_over = day; let s = self.talk.fire("Overtime", None, false); self.apply(rig, s); return; }
        if ev == "UserPromptSubmit" && c.hour < 5 && self.claude_late != day { self.claude_late = day; let s = self.talk.fire("SleepStayUpTalk", None, false); self.apply(rig, s); return; }
        if ev == "SessionStart" && self.rand() < 0.3 { let s = self.talk.fire("AppAwareCoding", None, false); if self.apply(rig, s) { return; } }
        let cut = |s: &str, n: usize| s.chars().take(n).collect::<String>();
        match ev {
            "SessionStart" | "UserPromptSubmit" | "Notification" | "Stop" => {
                if let Some(a) = anim_for(ev) { self.play(rig, a); }
                let text = match ev {
                    "SessionStart" => self.talk.tr("claude.start"),
                    "UserPromptSubmit" => i18n::t(&self.talk.lang, "claude.task", &[("p", &cut(evt["prompt"].as_str().unwrap_or(""), 90))]),
                    "Notification" => evt["message"].as_str().filter(|m| !m.is_empty()).map_or_else(|| self.talk.tr("claude.needs"), str::to_owned),
                    _ => self.talk.tr("claude.done"),   // with a reply, win.rs streams her one-line summary over this
                };
                self.talk.show(&text, if ev == "Notification" { 0.0 } else { 4000.0 });   // Notification: stays until you click her
                if ev == "Notification" && evt.get("demo").is_none() { self.talk.attention_voice(); }
            }
            "PreToolUse" => {
                let tool = evt["tool_name"].as_str().unwrap_or("");
                let has = |ks: &[&str]| ks.iter().any(|k| tool.contains(k));
                let kind = if has(&["Edit", "Write", "Notebook"]) { "Edit" } else if has(&["Read", "Grep", "Glob", "LS"]) { "Read" } else if has(&["Bash", "PowerShell"]) { "Bash" } else { return };
                if !self.busy { if let Some(a) = anim_for(kind) { self.play(rig, a); } }
                if self.t - self.last_tool_bubble < 1.5 { return; }   // tool calls come in bursts
                self.last_tool_bubble = self.t;
                let s = |k: &str| t[k].as_str().unwrap_or("").to_owned();
                let file = s("file_path");
                let what = if kind == "Bash" { cut(&[s("description"), s("command")].into_iter().find(|x| !x.is_empty()).unwrap_or_default(), 80) }
                    else { file.rsplit(['/', '\\']).next().filter(|b| !b.is_empty()).map_or_else(|| s("pattern"), str::to_owned) };
                let key = match kind { "Edit" => "claude.edit", "Read" => "claude.read", _ => "claude.run" };
                let line = i18n::t(&self.talk.lang, key, &[("w", &what)]);
                if file.is_empty() { self.talk.show(&line, 2500.0); }
                else {   // a click shows the file in Explorer (main.js claude.clickShow)
                    let full = std::path::Path::new(evt["cwd"].as_str().unwrap_or("")).join(&file);
                    self.talk.show_action(&format!("{line}\n{}", self.talk.tr("claude.clickShow")), 4000.0, &format!("file:{}", full.display()));
                }
            }
            _ => {}
        }
    }

    // --- chat (pet.js sayStart / sayToken / sayEnd and the chat box) ---
    fn mouth(rig: &mut Rig, on: bool) {
        if !rig.has("talk_happy_long") { return; }
        if on { let _ = rig.ctl.animation_state.set_animation_by_name(T_MOUTH, "talk_happy_long", true); } else { rig.ctl.animation_state.set_empty_animation(T_MOUTH, 0.2); }
    }
    /// The chat box opened: the game's "Lilith~?" node.
    pub fn call_lilith(&mut self, rig: &mut Rig) { let s = self.talk.fire("CallLilith", None, false); self.apply(rig, s); self.menu_after_call = true; }

    /// A click on her bubble: a chip (Some(index)) or the bubble itself. Returns the action for win.rs to run
    /// (copy:/open:/file:/music); "reply" (Claude's full reply) and "dismiss" are handled here.
    pub fn bubble_click(&mut self, rig: &mut Rig, chip: Option<usize>) -> Option<String> {
        self.menu_after_call = false;
        if let Some(i) = chip {
            return match self.talk.pick(i) {
                crate::talk::Picked::Said(s) => { self.apply(rig, Some(s)); None }
                crate::talk::Picked::Music => Some("music".into()),
                crate::talk::Picked::Answer(port, a) => Some(format!("answer:{port}:{a}")),
                crate::talk::Picked::Dbg(k) => { self.debug_cmd(rig, k); None }
                crate::talk::Picked::Nothing => None,
            };
        }
        match self.talk.click()?.as_str() {
            "reply" => { let t = if self.claude_reply.trim().is_empty() { self.talk.tr("claude.nothing") } else { self.claude_reply.trim().to_owned() }; self.talk.show_action(&t, 0.0, "dismiss"); None }
            "dismiss" => None,
            a => Some(a.to_owned()),
        }
    }
    /// You pressed Enter: a little reaction while she thinks.
    pub fn chat_sent(&mut self, rig: &mut Rig) {
        self.menu_after_call = false;
        if self.busy || self.dragging || self.tucked { return; }
        let a = self.pick(&rig.outfit.actions[..4.min(rig.outfit.actions.len())]);
        self.play(rig, a);
    }
    pub fn chat_start(&mut self, rig: &mut Rig) {
        self.streamed.clear();
        self.talk.stop();
        self.talk.show("…", 0.0);
        Self::mouth(rig, true);
        if self.rand() < 0.6 && !self.busy && !self.dragging && !self.tucked && std::ptr::eq(rig.outfit, &CASUAL) {
            let shows: Vec<&str> = SHOW_TALK.iter().copied().filter(|a| rig.has(a)).collect();
            if !shows.is_empty() { let a = self.pick(&shows); self.play(rig, a); }
        }
    }
    pub fn chat_token(&mut self, t: &str) { self.streamed.push_str(t); let s = self.streamed.trim_start().to_owned(); self.talk.stream(&s); }
    pub fn chat_end(&mut self, rig: &mut Rig) {
        Self::mouth(rig, false);
        let s = self.streamed.trim();
        let text = if s.is_empty() { "…".to_owned() } else { s.to_owned() };
        self.talk.show(&text, (text.chars().count() as f64 * 70.0).max(5000.0));
    }
    pub fn chat_error(&mut self, rig: &mut Rig, msg: &str) { Self::mouth(rig, false); self.talk.show(msg, 8000.0); }

    /// lilith-mcp: Claude asked her to say, emote, ask or notify (Drive sessions only).
    pub fn on_mcp(&mut self, rig: &mut Rig, e: &serde_json::Value) {
        let s = |k: &str| e[k].as_str().unwrap_or("").to_owned();
        match e["tool"].as_str().unwrap_or("") {
            "say" => self.talk.show_default(&s("text")),
            "emote" => {
                if self.busy || self.dragging || self.tucked || self.activity.is_some() { return; }
                let a = rig::MOOD_ANIM.iter().find(|(k, _)| *k == s("name")).map(|(_, a)| a[std::ptr::eq(rig.outfit, &PAJAMAS) as usize]);
                if let Some(a) = a { self.play(rig, a); }
            }
            "notify" => { self.talk.show_action(format!("{}\n{}", s("title"), s("body")).trim(), 0.0, "dismiss"); self.talk.attention_voice(); }
            "ask" => {
                let choices: Vec<String> = e["choices"].as_array().into_iter().flatten().filter_map(|c| c.as_str()).map(str::to_owned).collect();
                if let Some(port) = e["reply_port"].as_u64().and_then(|p| u16::try_from(p).ok()) { self.talk.ask(&s("question"), &choices, port); self.talk.attention_voice(); }
            }
            _ => {}
        }
    }

    /// Drive mode: a tool failed (plan: error = worried).
    pub fn claude_worried(&mut self, rig: &mut Rig) {
        if self.busy || self.dragging || self.tucked { return; }
        let a = rig::MOOD_ANIM.iter().find(|(k, _)| *k == "sad").map(|(_, a)| a[std::ptr::eq(rig.outfit, &PAJAMAS) as usize]);
        if let Some(a) = a { self.play(rig, a); }
    }

    /// alive.js onDay: 2/4/6 h in one app, no break for 2 h, no lunch: kept for a free moment (break and lunch soon).
    pub fn day_event(&mut self, e: lilith_core::day::DayEvent) {
        use lilith_core::day::DayEvent as D;
        let soon = matches!(e, D::Break { .. } | D::Lunch);
        self.day_q.push((e, self.t));
        if soon { self.day_check_at = self.day_check_at.min(self.t + 3.0); }
    }

    fn say_day(&mut self, rig: &mut Rig) {
        use lilith_core::day::DayEvent as D;
        const BREAK_LINES: &[i64] = &[1000109, 1000057, 2100091];   // "You've been busy for a while now... how about a little break?"
        const LUNCH_LINES: &[i64] = &[1000111, 1000055, 200395];    // "Don't forget to eat, okay~"
        let t = self.t;
        self.day_q.retain(|(_, at)| t - at < 2.0 * 3600.0);   // old news
        if self.day_q.is_empty() || self.talk.chain_on() || self.busy || self.away_since.is_some() || t - self.day_talk_at < 600.0 { return; }
        if self.dozing || self.sulking || self.tucked { return; }
        let (e, _) = self.day_q.remove(0);
        self.day_talk_at = t;
        match e {
            D::Break { .. } => { self.talk.say_line(Filter::Ids(BREAK_LINES)); }
            D::Lunch => { self.talk.say_line(Filter::Ids(LUNCH_LINES)); }
            D::Hours { app, h, since, .. } => {
                let lang = self.talk.lang.clone();
                let hs = h.to_string();
                let text = match since {
                    Some(hr) => {
                        let at = crate::talk::hour_words(&lang, hr);
                        i18n::t(&lang, "day.since", &[("app", &app), ("t", &at), ("h", &hs)])
                    }
                    None => i18n::t(&lang, "day.hours", &[("app", &app), ("h", &hs)]),
                };
                self.talk.show(&text, 7000.0);
                if std::ptr::eq(rig.outfit, &CASUAL) && !self.dragging {
                    let shows: Vec<&str> = SHOW_TALK.iter().copied().filter(|a| rig.has(a)).collect();
                    if !shows.is_empty() { let a = self.pick(&shows); self.play(rig, a); }
                }
            }
        }
    }

    /// life.js walk: the rig's root motion moves the window (win.rs applies walk_step), 2.5-6.5 s.
    pub fn start_walk(&mut self, rig: &mut Rig, dir: i32) {
        self.busy = true;
        self.then = None;
        self.walk = Some((dir, 2.5 + self.rand() * 4.0, 0.0));
        rig.ctl.animation_state.set_empty_animation(T_FACE, 0.2);
        let _ = rig.ctl.animation_state.set_animation_by_name(T_BODY, if dir < 0 { "left_casual_walk" } else { "right_casual_walk" }, true);
    }

    /// Walk over, or blocked (screen edge, a click): walk-end pose facing that way, then idle.
    pub fn stop_walk(&mut self, rig: &mut Rig) {
        let Some((d, ..)) = self.walk.take() else { return };
        self.walk_step = 0;
        match rig.play(if d < 0 { "left_casual_walkend" } else { "right_casual_walkend" }, false) {
            Some(e) => { self.busy = true; self.then = Some((e, Then::WalkEnd(d))); }
            None => self.idle(rig),
        }
    }

    /// pet.js onTuck: she fades out where she stands; everything she was doing ends.
    pub fn tuck_start(&mut self, rig: &mut Rig, on: bool) {
        self.tucked = on;
        self.walk = None;
        self.end_activity(rig);
        if self.patting { self.stop_pat(rig); }
        if self.sulking { self.end_sulk(rig, false); }
        self.down = None;
        self.dozing = false;
        self.back_turned = false;
        self.then = None;
        self.busy = true;
        self.talk.stop();
        rig.ctl.animation_state.set_empty_animation(T_FACE, 0.15);
        rig.ctl.animation_state.set_empty_animation(T_MOUTH, 0.15);
    }

    /// pet.js onTuckComplete: the window has moved; the new pose is built before she fades back in.
    pub fn tuck_done(&mut self, rig: &mut Rig, on: bool, right: bool) {
        rig.tuck_pose(on, right);
        if on { self.busy = true; } else { let g = rig.outfit.greet; self.play(rig, g); }
    }

    /// Caught mid-fall.
    pub fn caught(&mut self) { self.falling = false; }

    pub fn tick(&mut self, rig: &mut Rig, v: &View, cursor: (i32, i32), dt: f64) -> Act {
        self.t += dt;
        if cursor != self.cursor { self.cursor = cursor; self.cursor_at = self.t; }
        let mut act = Act::None;

        // pressed: rubbing her head is a pat, moving > 6 px is a drag
        if let Some(d) = &self.down {
            let moved = ((cursor.0 - d.x) as f64).hypot((cursor.1 - d.y) as f64);
            if d.head > 0.0 && !self.dragging && moved < d.head * 2.5 {
                if moved > 4.0 * v.dpi { self.start_pat(rig); }
            } else if !self.dragging && moved > 6.0 * v.dpi {
                let grab = d.grab;
                self.stop_pat(rig);
                if self.change_to.is_some() { self.finish_change(rig, true); }   // dragged mid-change: just swap the skin
                if self.sulking { self.end_sulk(rig, false); }
                self.dozing = false;
                self.back_turned = false;
                self.walk = None;
                let asleep = matches!(self.activity, Some(Activity::Sleep | Activity::Waking));
                if asleep { self.keep_pillow(rig); }   // pulled out of bed: she takes her pillow along
                self.end_activity(rig);
                self.talk.mood.drag(asleep, Clock::now().ms);
                self.talk.stop();
                self.dragging = true;
                self.falling = false;
                self.then = None;
                let s = self.talk.fire("DragStart", None, true);
                if let Some(s) = s { self.apply(rig, Some(Said { act: None, ..s })); }   // her falling pose stays
                self.busy = true;
                rig.ctl.animation_state.set_empty_animation(T_FACE, 0.1);
                let _ = rig.ctl.animation_state.set_animation_by_name(T_BODY, rig.outfit.falling, true);
                act = Act::StartDrag { grab };
            }
        }

        // outfit change: snap, then swap when it completes
        if self.change_to.is_some() && !self.dragging && self.then.is_none() && self.t >= self.change_at {
            let snap = rig.outfit.snap;
            match rig.play(snap, false) { Some(e) => self.then = Some((e, Then::Changed)), None => self.finish_change(rig, false) }
        }

        // one-shot actions: back to idle (or finish the change) when they end; anything that replaced them cancels
        if let Some((e, _)) = self.then {
            match rig.current(T_BODY) {
                Some((cur, _)) if cur == e => if rig.finished(e) {
                    let (_, then) = self.then.take().unwrap();
                    match then {
                        Then::Idle => self.idle(rig),
                        Then::Changed => self.finish_change(rig, false),
                        Then::WalkEnd(d) => self.play(rig, if d < 0 { "left_casual_idle" } else { "right_casual_idle" }),   // stays facing that way a moment
                        Then::EndChair => { self.end_activity(rig); self.idle(rig); }
                        Then::Snap => match rig.play("sleep_pajamas_snap", false) { Some(e) => self.then = Some((e, Then::WokeUp)), None => self.woke_up(rig) },
                        Then::WokeUp => self.woke_up(rig),
                        Then::Prop => self.prop_next(rig),
                        Then::SitDown => self.sit_or_lie(rig),
                        Then::Sway => if self.activity == Some(Activity::Music) { if self.music_on { self.sway(rig) } else { self.activity = None; self.idle(rig); } },
                        Then::SatUp => { self.end_activity(rig); self.idle(rig); self.idle_timer = 8.0 + self.rand() * 10.0; }
                        Then::LieUp => { self.end_activity(rig); self.stand_up_play(rig, "lie_pajamas_stand_up"); }
                    }
                },
                _ => {
                    self.then = None;
                    if self.change_to.is_some() { self.finish_change(rig, true); }
                    if self.activity == Some(Activity::Music) { self.activity = None; }   // something else took over the sway
                    if !self.props_q.is_empty() || (self.activity.is_none() && !rig.props.is_empty()) { self.props_q.clear(); self.props_off(rig); }   // interrupted: her outfit's skins back
                }
            }
        }

        let due: Vec<Later> = { let t = self.t; let (d, keep): (Vec<_>, Vec<_>) = self.pending.drain(..).partition(|(at, _)| *at <= t); self.pending = keep; d.into_iter().map(|x| x.1).collect() };
        for l in due {
            match l {
                Later::Comeback(ms) => self.comeback(rig, ms),
                Later::Pout => self.pout(rig),
                Later::Act(k) => { self.idle(rig); match k { 1 => { rig.apply_outfit(&PAJAMAS); self.go_sleep(rig); } 2 => self.sit_down(rig), 3 => { rig.apply_outfit(&PAJAMAS); self.lie_down(rig); } _ => { rig.apply_outfit(&CASUAL); self.pull_chair(rig); } } }
                Later::AfternoonNap(ms) => {
                    let h = Clock::now().hour;
                    if !((12..17).contains(&h) && self.talk.say_line(Filter::Ids(&[1000228]))) { self.comeback(rig, ms); }   // "Lilith's just having an afternoon nap!"
                }
            }
        }
        let sounds: Vec<String> = std::mem::take(&mut *rig.sounds.borrow_mut());
        for k in sounds { self.talk.sfx(&k); }
        let said = self.talk.tick(dt);
        self.apply(rig, said);
        if self.t >= self.milestone_at { self.milestone_at = self.t + 60.0; self.milestone(rig); }
        if self.t >= self.day_check_at { self.day_check_at = self.t + 60.0; self.say_day(rig); }
        if self.sulking && Clock::now().ms > self.talk.mood.sulk_until { self.end_sulk(rig, false); }
        self.look(rig, v, dt);
        if let Some((dir, left, carry)) = self.walk.as_mut() {
            *carry += WALK_SPEED * dt / v.zoom * *dir as f64;   // zoom: skeleton units per physical px
            self.walk_step = carry.trunc() as i32;
            *carry -= self.walk_step as f64;
            *left -= dt;
            if *left <= 0.0 { self.stop_walk(rig); }
        }
        if self.setup.is_some() { self.setup_tick(rig); }
        else if rig.cues.borrow_mut().drain(..).any(|e| e == "loop_end") && self.music_on && self.activity == Some(Activity::Music) {
            // the casual sway has an intro and outro around its loop: the middle repeats while the song plays
            if let Some((e, _)) = self.then.as_ref().filter(|t| matches!(t.1, Then::Sway)).map(|t| (t.0, ())) { rig.rewind(e, if std::ptr::eq(rig.outfit, &CASUAL) { 0.47 } else { 0.0 }); }
        }
        self.activity_tick(rig);
        if self.demo.is_some() { self.demo_tick(rig); }
        if self.menu_after_call && !self.talk.chain_on() && !self.talk.audio.speaking() { self.menu_after_call = false; self.talk.talk_menu(0); }
        if !self.busy && self.demo.is_none() && !self.bar_open && !self.dragging && !self.falling && self.down.is_none() && !self.sulking && !self.dozing && !self.talk.chain_on() { self.idle_timer -= dt; if self.idle_timer <= 0.0 { self.next_behavior(rig); } }
        act
    }

    /// life.js nextBehavior, standing part: an action from her outfit (with the time-of-day bias), now and then one her
    /// mood picks, and the game's idle chatter. Also walks, the sofa, the afternoon snack and sleep.
    fn next_behavior(&mut self, rig: &mut Rig) {
        let c = Clock::now();
        let p = period(c.hour);
        let casual = std::ptr::eq(rig.outfit, &CASUAL);
        let bias: &[&str] = match p { "morning" => IDLE_BIAS_MORNING, "evening" => IDLE_BIAS_EVENING, "night" => IDLE_BIAS_NIGHT, _ => &[] };
        let mut pool: Vec<&str> = rig.outfit.actions.to_vec();
        pool.extend(bias.iter().copied().filter(|a| rig.has(a) && (a.contains("pajamas") != casual)));
        let idle_min = (self.t - self.last_touch) / 60.0;
        if p == "night" && !casual && !self.perched && idle_min > 3.0 && self.t > self.pillow_until && self.rand() < 0.5 && rig.has("sleep_pajamas_lie_down") { self.go_sleep(rig); return; }   // the bed goes on the floor, never on a title bar
        if self.perched && self.rand() < 0.6 { if casual { self.sit_down(rig) } else { self.lie_down(rig) } return; }   // on a window: often sits (pajamas: lies) on its edge
        if !casual && !self.perched && p != "night" && self.rand() < 0.15 { self.lie_down(rig); return; }   // pajamas, daytime: flops down on the floor
        if self.music_on { self.sway(rig); return; }   // Spotify is playing: she listens instead of her usual routine
        let r = self.rand();
        // life.js: afternoon snack, then chair below 0.12, walk below 0.30
        if casual && !self.perched && (14..17).contains(&c.hour) && self.snack_day != c.date_key() && r < 0.25 {   // afternoon dessert, once a day
            self.snack_day = c.date_key();
            if self.prop_show(rig, &["stand_casual_dessert_up", "stand_casual_dessert_idle", "stand_casual_dessert_idle", "stand_casual_dessert_idle"]) { return; }
        }
        if casual && !self.perched && r < 0.12 && rig.has("stand_casual_to_sofa") { self.pull_chair(rig); return; }
        if casual && !self.perched && (0.12..0.30).contains(&r) && rig.has("left_casual_walk") { let d = if self.rand() < 0.5 { -1 } else { 1 }; self.start_walk(rig, d); return; }
        let r = self.rand();
        let a = match self.talk.mood.pool(c.ms, casual, r) { Some(m) => self.pick(m), None => self.pick(&pool) };
        self.play(rig, a);
        if self.rand() < 0.35 * self.talk.rate() {
            let s = self.talk.fire("Idle", None, false);
            if !self.apply(rig, s) && !period_re(p).is_some_and(|re| self.talk.say_line(Filter::En(re))) { self.talk.say_line(Filter::Any); }
        }
    }

    /// life.js checkClock: when the time of day changes she remarks on it (the game's TimeNight / late-night nodes first).
    pub fn check_period(&mut self, rig: &mut Rig, hour: u32) {
        let p = period(hour);
        let changed = self.period.is_some_and(|q| q != p);
        self.period = Some(p);
        if !changed || p == "morning" || self.busy || self.dragging || self.sulking { return; }
        let trig = if p == "night" { Some(if hour < 5 { "TimeLateNight" } else { "TimeNight" }) } else { None };
        let s = trig.and_then(|t| self.talk.fire(t, None, false));
        if !self.apply(rig, s) { if let Some(re) = period_re(p) { self.talk.say_line(Filter::En(re)); } }
    }

    /// alive.js onSys: system idle seconds every ~15 s. She notices you leave and come back, dozes after an hour away,
    /// and nags you to bed after midnight.
    pub fn sys_idle(&mut self, rig: &mut Rig, idle_s: f64) {
        let c = Clock::now();
        match self.night.check(idle_s, c.ms, c.hour) {
            Some(lilith_life::mood::NightEv::Reset) => if self.sulking { self.end_sulk(rig, false); },
            Some(lilith_life::mood::NightEv::Nag(n)) if !self.dragging => self.nag(rig, n),
            _ => {}
        }
        if idle_s >= 600.0 && self.away_since.is_none() { self.away_since = Some(c.ms - (idle_s * 1000.0) as i64); }
        if let Some(a) = self.away_since {
            if !self.dozing && c.ms - a >= 3_600_000 { self.doze(rig); }
            if !self.locked && idle_s < 20.0 { self.back(rig, c.ms - a); }
        }
    }

    /// Lock / unlock / suspend / resume.
    pub fn sys_event(&mut self, rig: &mut Rig, ev: &str) {
        let now = Clock::now().ms;
        match ev {
            "lock" | "suspend" => { self.locked = true; self.away_since.get_or_insert(now); }
            "act-chair" | "act-sleep" | "act-sit" | "act-lie" if self.activity.is_none() && !self.tucked => {   // test aid (--act), after her greeting
                let k = match ev { "act-sleep" => 1, "act-sit" => 2, "act-lie" => 3, _ => 0 };
                self.pending.push((self.t + 6.0, Later::Act(k)));
            }
            "unlock" | "resume" => { self.locked = false; if let Some(a) = self.away_since { self.back(rig, now - a); } }
            _ => {}
        }
    }

    fn doze(&mut self, rig: &mut Rig) {
        if self.dragging || self.sulking || self.dozing || self.tucked || matches!(self.activity, Some(Activity::Sleep | Activity::Waking)) { return; }
        self.dozing = true;
        if !std::ptr::eq(rig.outfit, &CASUAL) && !self.perched { self.end_activity(rig); self.go_sleep(rig); return; }   // pajamas: to bed
        if self.activity.is_some() { return; }   // in her chair: she dozes there
        self.busy = true;
        self.then = None;
        rig.ctl.animation_state.set_empty_animation(T_FACE, 0.2);
        let a = if std::ptr::eq(rig.outfit, &CASUAL) { "stand_casual_drowsy" } else { "stand_pajamas_drowsy_slump" };
        if rig.has(a) { let _ = rig.ctl.animation_state.set_animation_by_name(T_BODY, a, true); }
    }

    fn back(&mut self, rig: &mut Rig, ms: i64) {
        self.away_since = None;
        let asleep = self.activity == Some(Activity::Sleep);
        if self.dozing && asleep {   // daytime nap: up she gets; at night she stirs and sleeps on
            self.dozing = false;
            if std::ptr::eq(Self::clock_outfit(Clock::now().hour), &CASUAL) { self.wake(rig); } else { self.sleep_move(rig, "sleep_pajamas_mumble"); }
            return;
        }
        if self.dozing && self.activity.is_some() { self.dozing = false; return; }
        if self.dozing {
            self.dozing = false;
            let a = if std::ptr::eq(rig.outfit, &CASUAL) { "stand_casual_perk_yawn" } else { "stand_pajamas_yawn" };
            self.play(rig, a);
            self.pending.push((self.t + 1.5, Later::AfternoonNap(ms)));
            return;
        }
        if asleep && ms >= 600_000 { self.sleep_move(rig, "sleep_pajamas_mumble"); return; }
        if ms < 600_000 || self.dragging || self.busy || self.sulking { return; }
        self.look_at_you(1.2);
        self.pending.push((self.t + 0.8, Later::Comeback(ms)));
    }

    /// The game's comeback lines by how long you were gone (alive.js comeback).
    fn comeback(&mut self, rig: &mut Rig, ms: i64) {
        let mut ids = vec![820010, 820011, 820012];
        if ms >= 3_600_000 { ids.push(820014); }
        if ms >= 12 * 3_600_000 { ids.push(820013); }
        let s = self.talk.fire_ids(&ids);
        if !self.apply(rig, s) { let s = self.talk.fire("Greet", None, false); self.apply(rig, s); }
    }

    /// What you're using, after 8 s in front (main.js onForeground; at most every 30 min per kind there).
    pub fn on_app(&mut self, rig: &mut Rig, kind: &str) {
        if self.dragging || self.busy || self.sulking || self.dozing || self.talk.chain_on() || self.change_to.is_some() || self.rand() > 0.6 * self.talk.rate() { return; }
        let h = Clock::now().hour;
        match kind {
            "coding" => { if !(5..23).contains(&h) { self.talk.say_id(2051300); } else { let s = self.talk.fire("AppAwareCoding", None, false); self.apply(rig, s); } }
            "video" => { let s = self.talk.fire("AppAwareVideo", None, false); self.apply(rig, s); }
            "browsing" => { self.talk.say_id(2051297); }
            "design" => { self.talk.say_id(2051298); }
            "chat" => { self.talk.say_id(2051299); }
            _ => {}
        }
    }

    /// A private window in front (password manager, private browsing, sign-in): she turns her back until you leave it.
    pub fn on_private(&mut self, rig: &mut Rig, on: bool) {
        if on {
            if self.busy || self.dragging || self.sulking || self.dozing || self.talk.chain_on() || !std::ptr::eq(rig.outfit, &CASUAL) { return; }
            self.back_turned = true;
            self.busy = true;
            self.then = None;
            self.talk.stop();
            let st = &mut rig.ctl.animation_state;
            st.set_empty_animation(T_FACE, 0.2);
            let _ = st.set_animation_by_name(T_BODY, "stand_casual_back_prepare", false);
            let _ = st.add_animation_by_name(T_BODY, "stand_casual_back", true, 0.0);
        } else if self.back_turned {
            self.back_turned = false;
            self.idle(rig);
        }
    }


    /// alive.js nag's pout: tsundere / pout, a wronged face and the game's Overtime line.
    fn pout(&mut self, rig: &mut Rig) {
        let a = if std::ptr::eq(rig.outfit, &PAJAMAS) { "stand_pajamas_tsundere" } else { "stand_casual_pout" };
        if !self.busy && !self.sulking && rig.has(a) { self.play(rig, a); }
        if rig.face_free() { let _ = rig.ctl.animation_state.set_animation_by_name(T_FACE, "emoji_wronged_1", false); }
        let s = self.talk.fire("Overtime", None, true);
        self.apply(rig, s);
    }

    /// alive.js nag: still up after midnight. 1 a yawn, 2 tense, 3 a pout, 4 her back to you until you go to bed.
    fn nag(&mut self, rig: &mut Rig, n: u32) {
        let paj = std::ptr::eq(rig.outfit, &PAJAMAS);
        let act = |p: &mut Self, rig: &mut Rig, a: &str| if !p.busy && !p.sulking && rig.has(a) { p.play(rig, a); };
        if self.activity == Some(Activity::Sleep) && n <= 3 {
            if n == 3 {   // she gets up to tell you: awake, then the pout 8 s later
                self.talk.mood.add(-5.0, Clock::now().ms);
                self.wake(rig);
                self.pending.push((self.t + 8.0, Later::Pout));
                return;
            }
            self.sleep_move(rig, if n == 1 { "sleep_pajamas_mumble" } else { "sleep_pajamas_rub_eyes" });
            let s = self.talk.fire("SleepStayUpTalk", None, true);
            self.apply(rig, s.map(|s| Said { act: None, ..s }));
            return;
        }
        match n {
            1 => {
                act(self, rig, if paj { "stand_pajamas_yawn" } else { "stand_casual_yawn" });
                let s = self.talk.fire("TimeLateNight", None, true).or_else(|| self.talk.fire("Overtime", None, true));
                self.apply(rig, s);
            }
            2 => {
                act(self, rig, if paj { "stand_pajamas_tsundere" } else { "stand_casual_tense" });
                let s = self.talk.fire("Overtime", None, true);
                if !self.apply(rig, s) { let t = self.talk.tr("mood.hmph"); self.talk.show(&t, 3000.0); }
            }
            3 => { self.talk.mood.add(-5.0, Clock::now().ms); self.pout(rig); }
            _ => {
                self.talk.mood.add(-5.0, Clock::now().ms);
                if self.activity == Some(Activity::Sleep) { return; }
                if paj && !self.perched {   // to bed without you, under the blanket
                    self.end_activity(rig);
                    self.go_sleep(rig);
                    let t = self.talk.tr("night.snub");
                    self.talk.show(&t, 6000.0);
                    return;
                }
                self.sulk(rig, 5 * 3_600_000, false);
                let t = self.talk.tr("night.turn");
                self.talk.show(&t, 6000.0);
            }
        }
    }

    /// alive.js sulk: her back to you (casual) or a pout (pajamas) for ms; three pats make up.
    fn sulk(&mut self, rig: &mut Rig, ms: i64, poke: bool) {
        if self.dragging { return; }
        self.talk.stop();
        self.sulking = true;
        self.busy = true;
        self.then = None;
        let now = Clock::now().ms;
        self.talk.mood.start_sulk(ms, poke, now);
        self.talk.mem.remember("sulk", now);
        let st = &mut rig.ctl.animation_state;
        st.set_empty_animation(T_FACE, 0.2);
        if std::ptr::eq(rig.outfit, &CASUAL) {
            let _ = st.set_animation_by_name(T_BODY, "stand_casual_back_prepare", false);
            let _ = st.add_animation_by_name(T_BODY, "stand_casual_back", true, 0.0);
        } else {
            let _ = st.set_animation_by_name(T_BODY, "stand_pajamas_tsundere", false);
            let _ = st.add_animation_by_name(T_BODY, PAJAMAS.idle, true, 0.0);
            let _ = st.add_animation_by_name(T_FACE, "emoji_wronged_1", true, 2.3);
        }
        if !self.talk.say_line(Filter::Ids(talk::HMPH)) { let t = self.talk.tr("mood.hmph"); self.talk.show(&t, 3000.0); }
    }

    fn sulk_click(&mut self, rig: &mut Rig, head: bool) {
        if self.talk.mood.sulk_click(head, Clock::now().ms) { return self.end_sulk(rig, true); }
        let t = self.talk.tr("mood.hmph");
        self.talk.show(&t, 2000.0);
    }

    fn end_sulk(&mut self, rig: &mut Rig, forgiven: bool) {
        if !self.sulking { return; }
        self.sulking = false;
        self.talk.mood.end_sulk(forgiven, Clock::now().ms);
        rig.ctl.animation_state.set_empty_animation(T_FACE, 0.2);
        if !forgiven { return self.idle(rig); }
        let a = if std::ptr::eq(rig.outfit, &CASUAL) { "stand_casual_shy_giggle" } else { "stand_pajamas_rub_head" };
        self.play(rig, a);
        if !self.talk.say_line(Filter::Ids(talk::MAKE_UP)) { let t = self.talk.tr("mood.forgive"); self.talk.show(&t, 4000.0); }
        self.look_at_you(2.5);
    }

    fn look(&mut self, rig: &mut Rig, v: &View, dt: f64) {
        if self.t > self.next_glance && self.t - self.cursor_at < 2.0 { self.look_at_you(0.0); self.next_glance = self.t + 45.0 + self.rand() * 60.0; }
        let anim = rig.current(T_BODY).map(|c| c.1).unwrap_or_default();
        let face = rig.current(T_FACE).map(|c| c.1).unwrap_or_default();
        let mut target = (0.0, 0.0);
        let allowed = !NO_LOOK.iter().any(|n| anim.contains(n)) && !NO_LOOK_PREFIX.iter().any(|n| anim.starts_with(n))
            && (face.is_empty() || face.contains("blink") || face.contains("none"));
        if self.t >= self.look_from && self.t < self.look_until && !self.dragging && !self.patting && allowed {
            if let Some(f) = rig.bone("face_front") {
                let (hx, hy) = v.to_screen(f);
                target = (((self.cursor.0 as f64 - hx) / (260.0 * v.dpi)).clamp(-1.0, 1.0), ((hy - self.cursor.1 as f64) / (320.0 * v.dpi)).clamp(-1.0, 1.0));
            }
        }
        let k = (dt * 5.0).min(1.0);
        self.look.0 += (target.0 - self.look.0) * k;
        self.look.1 += (target.1 - self.look.1) * k;
        rig.look = (self.look.0 as f32, self.look.1 as f32);
    }

    /// Prop skins and the wide frame for a routine (demo.js skinsFor + life.js frameFor/frameOn).
    fn frame_on(&mut self, rig: &mut Rig, props: Vec<&'static str>, anims: &[&str], rest: Option<&str>) {
        rig.props = props;
        let o = rig.outfit;
        rig.apply_outfit(o);
        rig.frame = rig.bounds_of(anims, rest);
        self.frame_dirty = true;
    }

    /// life.js sway: the game's stand_*_music (eyes closed, head swaying) while Spotify plays.
    fn sway(&mut self, rig: &mut Rig) {
        let a = if std::ptr::eq(rig.outfit, &CASUAL) { "stand_casual_music" } else { "stand_pajamas_music" };
        if self.activity.is_some_and(|a| a != Activity::Music) || !rig.has(a) { return self.idle(rig); }
        self.activity = Some(Activity::Music);
        self.busy = true;
        match rig.play(a, false) { Some(e) => self.then = Some((e, Then::Sway)), None => { self.activity = None; self.idle(rig); } }
    }

    /// life.js onMusic: Spotify's state changed (None: no Spotify session).
    pub fn on_music(&mut self, rig: &mut Rig, song: Option<&Song>) {
        let was = self.music_on;
        self.music_on = song.is_some_and(|s| s.playing);
        let name = song.filter(|s| !s.title.is_empty()).map(|s| if s.artist.is_empty() { s.title.clone() } else { format!("{} — {}", s.title, s.artist) });
        if name.is_some() { self.talk.song = name.clone(); }
        if self.tucked || self.setup.is_some() { return; }
        if self.music_on && self.listen {   // Listen along: her own voiced lines about your music
            let n = name.clone().unwrap_or_default();
            if !was && self.t - self.music_talk_at > 20.0 * 60.0 { self.music_talk_at = self.t; let s = self.talk.fire_ids(MUSIC_START); self.apply(rig, s); }
            else if was && n != self.last_song && !self.talk.say_line(Filter::Ids(SONG_LINES)) { let t = i18n::t(&self.talk.lang, "spotify.listen", &[("s", &n)]); self.talk.show(&t, 7000.0); }
        }
        if let Some(n) = name { self.last_song = n; }
        if self.music_on && !was {
            match self.activity {
                Some(Activity::Sleep) => { let s = self.talk.fire("SleepNoisyDisturb", None, true); self.apply(rig, s.map(|s| Said { act: None, ..s })); }
                Some(Activity::Sit) => Self::fidget(rig, "sit_casual_shake_leg", "sit_casual_idle"),
                Some(Activity::Lie) => { if rig.current(T_BODY).is_some_and(|c| c.1 == "lie_pajamas_idle") { Self::fidget(rig, "lie_pajamas_shake_leg", "lie_pajamas_idle"); } }
                None if !self.busy && !self.dragging && !self.talk.chain_on() => self.sway(rig),
                _ => {}
            }
        }
    }

    /// life.js propShow: each pose with its prop skin (cake, dessert, birthday confetti); her skins come back after.
    fn prop_show(&mut self, rig: &mut Rig, list: &[&'static str]) -> bool {
        if self.activity.is_some() || self.tucked || self.setup.is_some() || !std::ptr::eq(rig.outfit, &CASUAL) || !list.iter().all(|a| rig.has(a)) { return false; }
        self.busy = true;
        rig.ctl.animation_state.set_empty_animation(T_FACE, 0.2);
        self.props_q = list.iter().rev().copied().collect();
        self.prop_next(rig);
        true
    }
    fn prop_next(&mut self, rig: &mut Rig) {
        let Some(a) = self.props_q.pop() else { self.props_off(rig); return self.idle(rig) };
        // demo.js skinsFor
        rig.props = if a.contains("cake") || a.contains("dessert") { vec!["default/cake"] } else if a.contains("confetti") || a.starts_with("show_") { vec!["default/birthday"] } else { vec![] };
        let o = rig.outfit;
        rig.apply_outfit(o);
        match rig.play(a, false) { Some(e) => self.then = Some((e, Then::Prop)), None => { self.props_q.clear(); self.props_off(rig); self.idle(rig); } }
    }
    fn props_off(&mut self, rig: &mut Rig) { if !rig.props.is_empty() { rig.props.clear(); let o = rig.outfit; rig.apply_outfit(o); } }
    fn birthday_party(&mut self, rig: &mut Rig) {
        self.prop_show(rig, &["stand_casual_cake_up", "stand_casual_cake_idle", "stand_casual_cake_idle", "stand_casual_cake_end", "stand_casual_confetti", "stand_casual_gift_give"]);
    }

    /// alive.js milestone: 7, 30, 50... days together (and every year): confetti and a gift, once that day.
    fn milestone(&mut self, rig: &mut Rig) {
        if self.since_ms <= 0 || self.talk.name.is_none() { return; }
        let c = Clock::now();
        let day = |ms: i64| { use chrono::TimeZone; chrono::Local.timestamp_millis_opt(ms).single().map(|d| d.date_naive()) };
        let (Some(a), Some(b)) = (day(self.since_ms), day(c.ms)) else { return };
        let n = (b - a).num_days();
        let years = if n > 0 && n % 365 == 0 { n / 365 } else { 0 };
        let key = c.date_key();
        if self.talk.mem.str("milestone") == key || (years == 0 && !MILESTONES.contains(&n)) { return; }
        if self.busy || self.dragging || self.activity.is_some() || self.talk.chain_on() { return; }   // tried again in a minute
        self.talk.mem.set_str("milestone", key);
        self.talk.mood.add(10.0, c.ms);
        if !self.prop_show(rig, &["stand_casual_clap", "stand_casual_confetti", "stand_casual_gift_give"]) { self.play(rig, "stand_pajamas_magic_cast"); }
        let text = if years > 0 { self.talk.lines.by_id.get(&2051273).map(|l| l.text.replace("{years}", &years.to_string())) } else { None }
            .unwrap_or_else(|| if n == 7 { self.talk.tr("milestone.week") } else { i18n::t(&self.talk.lang, "milestone.days", &[("n", &n.to_string())]) });
        self.talk.show(&text, 8000.0);
    }

    /// life.js pullChair: summons the sofa and sits 20-60 s.
    fn pull_chair(&mut self, rig: &mut Rig) {
        self.activity = Some(Activity::Chair);
        self.busy = true;
        self.then = None;
        self.frame_on(rig, vec!["default/sofa"], SOFA, None);
        rig.ctl.animation_state.set_empty_animation(T_FACE, 0.2);
        let _ = rig.ctl.animation_state.set_animation_by_name(T_BODY, "stand_casual_to_sofa", false);
        let _ = rig.ctl.animation_state.add_animation_by_name(T_BODY, "sit_casual_sofa_idle", true, 0.0);
        self.act_at = self.t + 20.0 + self.rand() * 40.0;
    }

    /// life.js goSleep: to bed under the blanket, 30 min. shortcut: the uncovered nap (sleepBare, its lower floor) is not
    /// ported; she always sleeps covered, as life.js's own naps do.
    pub fn go_sleep(&mut self, rig: &mut Rig) {
        self.activity = Some(Activity::Sleep);
        self.busy = true;
        self.then = None;
        self.frame_on(rig, vec!["default/bedding"], SLEEP, Some("sleep_pajamas_idle"));
        rig.ctl.animation_state.set_empty_animation(T_FACE, 0.2);
        let _ = rig.ctl.animation_state.set_animation_by_name(T_BODY, "sleep_pajamas_lie_down", false);
        let _ = rig.ctl.animation_state.add_animation_by_name(T_BODY, "sleep_pajamas_idle", true, 0.0);
        self.act_at = self.t + SLEEP_S;
        self.act_check = self.t + 25.0;
        self.sleep_hello = self.t + 5.0;
        self.disturbs = 0;
    }

    fn asleep_idle(rig: &Rig) -> bool { rig.current(T_BODY).is_some_and(|(_, n)| n == "sleep_pajamas_idle") }

    /// life.js sleepMove: a movement in bed, then back to sleep (only from the sleeping pose).
    fn sleep_move(&mut self, rig: &mut Rig, anim: &str) {
        if self.activity != Some(Activity::Sleep) || !Self::asleep_idle(rig) { return; }
        let _ = rig.ctl.animation_state.set_animation_by_name(T_BODY, anim, false);
        let _ = rig.ctl.animation_state.add_animation_by_name(T_BODY, "sleep_pajamas_idle", true, 0.0);
    }

    /// Poked asleep (life.js): she mumbles and gets grumpier; she sleeps on.
    fn disturb(&mut self, rig: &mut Rig) {
        if self.t - self.last_disturb < 4.0 { return; }
        self.last_disturb = self.t;
        self.disturbs += 1;
        self.sleep_move(rig, "sleep_pajamas_mumble");
        let trig = match self.disturbs { 1 => "SleepDisturb", 2 => "SleepDisturbFatiguedFirst", _ => "SleepDisturbFatiguedSecond" };
        let s = self.talk.fire(trig, None, true);
        self.apply(rig, s.map(|s| Said { act: None, ..s }));   // her bed pose stays
    }

    /// life.js wake: rubs her eyes, vanishes from the bed (snap), fades in getting up on the floor.
    pub fn wake(&mut self, rig: &mut Rig) {
        if self.activity != Some(Activity::Sleep) { return; }
        self.activity = Some(Activity::Waking);
        match rig.play("sleep_pajamas_rub_eyes", false) { Some(e) => self.then = Some((e, Then::Snap)), None => self.woke_up(rig) }
    }

    fn woke_up(&mut self, rig: &mut Rig) {
        self.end_activity(rig);
        self.stand_up_play(rig, "sleep_pajamas_stand_up");
        let s = self.talk.fire("WakeUp", None, false);
        self.apply(rig, s.map(|s| Said { act: None, ..s }));
    }

    /// life.js standUpPlay: a stand-up starts at bed / lying height, so it plays from the moment she's on her feet.
    fn stand_up_play(&mut self, rig: &mut Rig, n: &str) {
        let at = rig.on_feet_at(n);
        match rig.play(n, false) {
            Some(e) => { rig.set_mix_duration(e, 0.0); rig.set_track_time(e, at); self.busy = true; self.then = Some((e, Then::Idle)); }
            None => self.idle(rig),
        }
    }

    /// life.js sitDown: on a window's title bar her legs dangle over it; the window drops by SIT_DROP first.
    fn sit_down(&mut self, rig: &mut Rig) {
        if !self.perched || !std::ptr::eq(rig.outfit, &CASUAL) || !rig.has("stand_casual_sit_down") { return self.idle(rig); }
        self.activity = Some(Activity::Sit);
        self.busy = true;
        self.then = None;
        self.act_at = self.t + 240.0 + self.rand() * 360.0;   // sits 4-10 min
        self.sit_req = Some(rig::SIT_DROP);
    }

    /// Pajamas have no sit poses: she lies on her front (life.js lieDown), on a title bar or on the floor. Snap-vanish
    /// into the pose; the window sinks once she's gone.
    fn lie_down(&mut self, rig: &mut Rig) {
        if !std::ptr::eq(rig.outfit, &PAJAMAS) || !rig.has("lie_pajamas_idle") { return self.idle(rig); }
        self.activity = Some(Activity::Lie);
        self.busy = true;
        self.then = None;
        self.act_at = self.t + 240.0 + self.rand() * 360.0;
        self.act_check = self.t + 9.0;
        self.lie_hello = self.t + 4.5;
        self.lie_sunk = false;
        rig.ctl.animation_state.set_empty_animation(T_FACE, 0.2);
        let _ = rig.ctl.animation_state.set_animation_by_name(T_BODY, "stand_pajamas_snap", false);
        let e = rig.ctl.animation_state.add_animation_by_name(T_BODY, "lie_pajamas_idle", true, 0.0).ok().map(|e| e.c_ptr() as usize);
        if let Some(e) = e { rig.set_mix_duration(e, 0.0); }   // vanished by then: no blend
    }

    fn sit_or_lie(&mut self, rig: &mut Rig) { if std::ptr::eq(rig.outfit, &CASUAL) { self.sit_down(rig) } else { self.lie_down(rig) } }

    /// win.rs moved the window for sit_req (ok: there was an edge / floor under her).
    pub fn sit_moved(&mut self, rig: &mut Rig, ok: bool) {
        match self.activity {
            Some(Activity::Sit) if !ok => { self.activity = None; self.perched = false; self.idle(rig); }   // not on a window after all
            Some(Activity::Sit) => {
                rig.ctl.animation_state.set_empty_animation(T_FACE, 0.2);
                let _ = rig.ctl.animation_state.set_animation_by_name(T_BODY, "stand_casual_sit_down", false);
                let _ = rig.ctl.animation_state.add_animation_by_name(T_BODY, "sit_casual_idle", true, 0.0);
                self.act_check = self.t + 9.0;
            }
            _ => {}
        }
    }

    fn fidget(rig: &mut Rig, anim: &str, back: &str) {
        let _ = rig.ctl.animation_state.set_animation_by_name(T_BODY, anim, false);
        let _ = rig.ctl.animation_state.add_animation_by_name(T_BODY, back, true, 0.0);
    }

    /// life.js endActivity: props off, standing frame back. The caller decides what she does next.
    pub fn end_activity(&mut self, rig: &mut Rig) {
        let Some(a) = self.activity.take() else { return };
        if matches!(a, Activity::Sit | Activity::Lie | Activity::Standing) || rig.seat_shift != 0.0 { self.sit_req = Some(0.0); }
        rig.props.clear();
        let o = rig.outfit;
        rig.apply_outfit(o);
        if rig.frame.take().is_some() { self.frame_dirty = true; }
    }

    fn activity_tick(&mut self, rig: &mut Rig) {
        match self.activity {
            Some(Activity::Chair) if self.t >= self.act_at && self.then.is_none() => {
                self.act_at = f64::MAX;
                match rig.play("sit_casual_get_off_sofa", false) { Some(e) => self.then = Some((e, Then::EndChair)), None => { self.end_activity(rig); self.idle(rig); } }
            }
            Some(Activity::Sleep) => {
                if self.sleep_hello > 0.0 && self.t >= self.sleep_hello { self.sleep_hello = -1.0; let s = self.talk.fire("Sleep", None, true); self.apply(rig, s.map(|s| Said { act: None, ..s })); }
                if self.t >= self.act_check {
                    self.act_check = self.t + 25.0;
                    if !Self::asleep_idle(rig) { return; }
                    if self.t >= self.act_at { self.wake(rig); return; }   // slept her 30 min: up by herself
                    if self.rand() < 0.3 {
                        self.sleep_move(rig, "sleep_pajamas_mumble");
                        if self.rand() < 0.4 { let s = self.talk.fire("Sleep", None, true); self.apply(rig, s.map(|s| Said { act: None, ..s })); }
                    }
                }
            }
            Some(Activity::Sit) if self.t >= self.act_check => {
                self.act_check = self.t + 9.0;
                let body = rig.current(T_BODY).map(|c| c.1).unwrap_or_default();
                if body == "stand_casual_sit_down" { return; }
                if self.t >= self.act_at {   // the sit-down played backwards, then back to a normal window position
                    self.activity = Some(Activity::Standing);
                    match rig.play("stand_casual_sit_down", false) { Some(e) => { rig.set_reverse(e); self.then = Some((e, Then::SatUp)); } None => { self.end_activity(rig); self.idle(rig); } }
                } else if self.music_on { if self.rand() < 0.8 { Self::fidget(rig, "sit_casual_shake_leg", "sit_casual_idle"); } }   // legs swinging to the music
                else if self.rand() < 0.5 {
                    let a = if self.rand() < 0.85 || self.t < self.look_until { "sit_casual_shake_leg" } else { "sit_casual_turnhead" };   // the head turn just once in a while
                    Self::fidget(rig, a, "sit_casual_idle");
                }
            }
            Some(Activity::Lie) => {
                if !self.lie_sunk && rig.current(T_BODY).is_some_and(|c| c.1 == "lie_pajamas_idle") {   // appeared lying: thighs on the line, hand and hair over it
                    self.lie_sunk = true;
                    self.sit_req = Some(rig::LIE_THIGH - rig::LIE_HAIR);
                }
                if self.lie_hello > 0.0 && self.t >= self.lie_hello { self.lie_hello = -1.0; let s = self.talk.fire("PajamasIdleLie", None, false); self.apply(rig, s.map(|s| Said { act: None, ..s })); }
                if self.t < self.act_check { return; }
                self.act_check = self.t + 9.0;
                let body = rig.current(T_BODY).map(|c| c.1).unwrap_or_default();
                if !body.starts_with("lie_") { return; }
                if self.t >= self.act_at {   // snap-vanish from the edge, fade in getting up
                    self.activity = Some(Activity::Standing);
                    match rig.play("lie_pajamas_snap", false) { Some(e) => self.then = Some((e, Then::LieUp)), None => { self.end_activity(rig); self.idle(rig); } }
                } else if body == "lie_pajamas_idle" && self.rand() < if self.music_on { 0.8 } else { 0.4 } {
                    let a = if self.adult && !self.music_on && self.rand() < 0.4 { "lie_pajamas_flirt" } else { "lie_pajamas_shake_leg" };
                    Self::fidget(rig, a, "lie_pajamas_idle");
                }
            }
            _ => {}
        }
    }

    /// Pulled out of bed she takes her pillow along (life.js sleep activity).
    pub fn keep_pillow(&mut self, rig: &mut Rig) { self.pillow_until = self.t + PILLOW_S; rig.bedding = true; let o = rig.outfit; rig.apply_outfit(o); }

    pub fn pillow_expired(&mut self, rig: &mut Rig) {
        if rig.bedding && self.t > self.pillow_until { rig.bedding = false; let o = rig.outfit; rig.apply_outfit(o); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_clothes_follow_life_js() {
        for h in 0..24 { assert_eq!(Pet::clock_outfit(h).name, if (8..21).contains(&h) { "casual" } else { "pajamas" }, "hour {h}"); }
    }

    #[test]
    fn view_maps_world_to_screen() {
        let v = View { x: 100, y: 50, w: 600.0, h: 800.0, zoom: 10.0, cx: 0.0, cy: 4000.0, dpi: 1.0 };
        assert_eq!(v.to_screen((0.0, 4000.0)), (400.0, 450.0));
        assert_eq!(v.to_screen((100.0, 3000.0)), (410.0, 550.0));
    }

    #[test]
    fn rand_stays_in_unit_range() {
        let mut p = Pet::new(42, Talk::load(std::path::Path::new("/nonexistent"), None, "en", 1));
        for _ in 0..1000 { let r = p.rand(); assert!((0.0..1.0).contains(&r)); }
    }

    /// LILITH_RIP=<rip folder> cargo test -p lilith-app real_pet -- --ignored
    #[test]
    #[ignore]
    fn real_pet() {
        let rip = std::path::PathBuf::from(std::env::var("LILITH_RIP").expect("LILITH_RIP"));
        let mut rig = Rig::load(&rip, 1.0 / 16.0).unwrap();
        let mut pet = Pet::new(7, Talk::load(&rip, None, "en", 7));
        let (w, h) = (600.0, 800.0);
        let (zoom, cx, cy) = rig.camera(w, h);
        let v = View { x: 0, y: 0, w, h, zoom, cx, cy, dpi: 1.0 };
        let step = |pet: &mut Pet, rig: &mut Rig, n: usize, cur: (i32, i32)| { let mut a = Act::None; for _ in 0..n { rig.update(1.0 / 60.0); let r = pet.tick(rig, &v, cur, 1.0 / 60.0); if r != Act::None { a = r; } } a };
        pet.check_clock(&mut rig, 12);
        assert_eq!(rig.outfit.name, "casual");
        step(&mut pet, &mut rig, 30, (0, 0));
        // clock crosses 21:00: snap, then pajamas
        pet.check_clock(&mut rig, 21);
        step(&mut pet, &mut rig, 600, (0, 0));
        assert_eq!(rig.outfit.name, "pajamas");
        // click on her belly: an action from the pajamas set
        let belly = v.to_screen(rig.bone("front_body_b").unwrap());
        let b = (belly.0 as i32, belly.1 as i32);
        pet.input(&mut rig, &v, Input::Down(b.0, b.1));
        pet.input(&mut rig, &v, Input::Up);
        let anim = rig.current(T_BODY).unwrap().1;
        assert!(PAJAMAS.actions.contains(&anim.as_str()), "{anim}");
        // pat: press on the head and rub
        step(&mut pet, &mut rig, 400, (0, 0));
        let hd = v.to_screen(rig.bone("front_head").unwrap());
        let hp = (hd.0 as i32, hd.1 as i32 - 10);
        pet.input(&mut rig, &v, Input::Down(hp.0, hp.1));
        step(&mut pet, &mut rig, 5, (hp.0 + 6, hp.1));
        assert_eq!(rig.current(T_BODY).unwrap().1, "stand_pajamas_rub_head");
        step(&mut pet, &mut rig, 200, (hp.0 + 6, hp.1));   // keeps looping while held
        assert_eq!(rig.current(T_BODY).unwrap().1, "stand_pajamas_rub_head");
        pet.input(&mut rig, &v, Input::Up);
        // drag from the belly
        step(&mut pet, &mut rig, 300, (0, 0));
        pet.input(&mut rig, &v, Input::Down(b.0, b.1));
        let a = step(&mut pet, &mut rig, 3, (b.0 + 20, b.1 + 5));
        assert_eq!(a, Act::StartDrag { grab: b });
        assert_eq!(rig.current(T_BODY).unwrap().1, "stand_pajamas_falling");
        pet.input(&mut rig, &v, Input::Up);
        pet.landed(&mut rig, false);
        step(&mut pet, &mut rig, 400, (0, 0));
        assert_eq!(rig.current(T_BODY).unwrap().1, PAJAMAS.idle);
        // tray pick: back to casual
        pet.input(&mut rig, &v, Input::Outfit("casual"));
        step(&mut pet, &mut rig, 600, (0, 0));
        assert_eq!(rig.outfit.name, "casual");
        // tuck on the right edge: mirrored peek loop that keeps queueing itself; untuck: greet then idle
        pet.tuck_start(&mut rig, true);
        pet.tuck_done(&mut rig, true, true);
        step(&mut pet, &mut rig, 1500, (0, 0));   // 25 s: several peek passes
        assert_eq!(rig.current(T_BODY).unwrap().1, rig::PEEK_IDLE);
        assert_eq!(rig.ctl.skeleton.scale_x(), -1.0);
        pet.tuck_start(&mut rig, false);
        pet.tuck_done(&mut rig, false, false);
        assert_eq!(rig.ctl.skeleton.scale_x(), 1.0);
        step(&mut pet, &mut rig, 600, (0, 0));
        assert_eq!(rig.current(T_BODY).unwrap().1, CASUAL.idle);
        // walk right: mirrored walk loop, root motion handed to the window; a click ends it facing right, then idle
        pet.start_walk(&mut rig, 1);
        step(&mut pet, &mut rig, 2, (0, 0));
        assert!(pet.walk_step > 0, "walk step {}", pet.walk_step);
        assert_eq!(rig.ctl.skeleton.scale_x(), -1.0);
        unsafe { let r = (*rig.ctl.skeleton.c_ptr()).root; assert_eq!((*r).x, (*(*r).data).x); }
        pet.input(&mut rig, &v, Input::Down(b.0, b.1));
        pet.input(&mut rig, &v, Input::Up);
        assert_eq!(rig.current(T_BODY).unwrap().1, "right_casual_walkend");
        step(&mut pet, &mut rig, 900, (0, 0));
        assert_eq!(rig.current(T_BODY).unwrap().1, CASUAL.idle);
        assert_eq!(rig.ctl.skeleton.scale_x(), 1.0);
        // Claude Code: a Bash tool call -> magic cast + "Running ..." bubble; Notification sticks until a click
        pet.on_claude(&mut rig, &serde_json::json!({"hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_input": {"command": "cargo test"}}));
        assert_eq!(rig.current(T_BODY).unwrap().1, "stand_casual_magic_cast");
        step(&mut pet, &mut rig, 10, (0, 0));
        assert_eq!(pet.talk.bubble().unwrap().0, "Running cargo test");
        pet.on_claude(&mut rig, &serde_json::json!({"hook_event_name": "Notification", "message": "Claude needs your permission", "demo": true}));
        step(&mut pet, &mut rig, 1200, (0, 0));
        assert_eq!(pet.talk.bubble().unwrap().0, "Claude needs your permission");
        pet.input(&mut rig, &v, Input::Down(b.0, b.1));
        pet.input(&mut rig, &v, Input::Up);
        step(&mut pet, &mut rig, 60, (0, 0));
        assert!(pet.talk.bubble().is_none_or(|(t, _)| t != "Claude needs your permission"));
        // your day: 4 h in one app, said at the next free moment (checked once a minute)
        step(&mut pet, &mut rig, 600, (0, 0));
        pet.day_event(lilith_core::day::DayEvent::Hours { app: "Code".into(), kind: Some("coding".into()), h: 4, since: None });
        let mut said = false;
        for _ in 0..90 { step(&mut pet, &mut rig, 60, (0, 0)); if pet.talk.bubble().is_some_and(|(t, _)| t.contains("4 hours in Code")) { said = true; break; } }
        assert!(said);
        // her chair: sofa skin + a wider frame, sits, gets up when the time is up, standing frame back
        step(&mut pet, &mut rig, 600, (0, 0));
        pet.pull_chair(&mut rig);
        assert!(std::mem::take(&mut pet.frame_dirty));
        eprintln!("sofa frame {:?}", rig.frame);
        assert!(rig.frame.is_some() && rig.props == ["default/sofa"]);
        step(&mut pet, &mut rig, 600, (0, 0));   // to_sofa is 8.3 s
        assert_eq!(rig.current(T_BODY).unwrap().1, "sit_casual_sofa_idle");
        pet.act_at = pet.t;
        step(&mut pet, &mut rig, 2, (0, 0));
        assert_eq!(rig.current(T_BODY).unwrap().1, "sit_casual_get_off_sofa");
        step(&mut pet, &mut rig, 600, (0, 0));
        assert_eq!(pet.activity, None);
        assert!(rig.frame.is_none() && rig.props.is_empty() && pet.frame_dirty);
        pet.frame_dirty = false;
        // bed: frame cut at the bed's bottom; a poke makes her mumble and she sleeps on; woken she gets up standing
        rig.apply_outfit(&PAJAMAS);
        pet.idle(&mut rig);
        pet.go_sleep(&mut rig);
        let f = rig.frame.expect("bed frame");
        eprintln!("bed frame {f:?}, standing y {}", rig.data.y());
        assert!(f[2] > rig.data.width() && f[1] > rig.data.y());
        for _ in 0..1200 { step(&mut pet, &mut rig, 1, (0, 0)); if Pet::asleep_idle(&rig) { break; } }
        assert_eq!(rig.current(T_BODY).unwrap().1, "sleep_pajamas_idle");
        pet.input(&mut rig, &v, Input::Down(b.0, b.1));
        pet.input(&mut rig, &v, Input::Up);
        assert_eq!(pet.disturbs, 1);
        assert_eq!(rig.current(T_BODY).unwrap().1, "sleep_pajamas_mumble");
        assert_eq!(pet.activity, Some(Activity::Sleep));
        step(&mut pet, &mut rig, 600, (0, 0));
        pet.wake(&mut rig);
        let mut stood = false;
        for _ in 0..1200 { step(&mut pet, &mut rig, 1, (0, 0)); if rig.current(T_BODY).is_some_and(|(_, n)| n == "sleep_pajamas_stand_up") { stood = true; break; } }
        assert!(stood && pet.activity.is_none() && rig.frame.is_none());
        let at = rig.on_feet_at("sleep_pajamas_stand_up");
        eprintln!("stand_up on feet at {at}");
        step(&mut pet, &mut rig, 600, (0, 0));
        assert_eq!(rig.current(T_BODY).unwrap().1, PAJAMAS.idle);
        // lying on the floor (pajamas): snap-vanish, the window sinks under her, root held; gets up standing
        let root_y = |rig: &Rig| unsafe { (*(*rig.ctl.skeleton.c_ptr()).root).y };
        pet.lie_down(&mut rig);
        for _ in 0..600 { step(&mut pet, &mut rig, 1, (0, 0)); if pet.sit_req.is_some() { break; } }
        assert_eq!(pet.sit_req.take(), Some(rig::LIE_THIGH - rig::LIE_HAIR));
        pet.sit_moved(&mut rig, true);
        step(&mut pet, &mut rig, 2, (0, 0));
        assert_eq!(root_y(&rig), -(rig::LIE_THIGH - rig.data.y()));
        (pet.act_at, pet.act_check) = (pet.t, pet.t);
        let mut up = false;
        for _ in 0..900 { step(&mut pet, &mut rig, 1, (0, 0)); if rig.current(T_BODY).is_some_and(|c| c.1 == "lie_pajamas_stand_up") { up = true; break; } }
        assert!(up && pet.activity.is_none() && pet.sit_req == Some(0.0));
        pet.sit_req = None;
        step(&mut pet, &mut rig, 2, (0, 0));
        assert_eq!(root_y(&rig), 0.0);
        step(&mut pet, &mut rig, 600, (0, 0));
        assert_eq!(rig.current(T_BODY).unwrap().1, PAJAMAS.idle);
        // sitting on a title bar (casual): the window drops first, then sit-down and the held sit loop; stands back up
        rig.apply_outfit(&CASUAL);
        pet.idle(&mut rig);
        pet.perched = true;
        pet.sit_down(&mut rig);
        assert_eq!(pet.sit_req.take(), Some(rig::SIT_DROP));
        pet.sit_moved(&mut rig, true);
        assert_eq!(rig.current(T_BODY).unwrap().1, "stand_casual_sit_down");
        step(&mut pet, &mut rig, 600, (0, 0));
        assert!(rig.current(T_BODY).unwrap().1.starts_with("sit_casual_"));
        assert_eq!(root_y(&rig), -rig::SIT_DROP);
        pet.act_at = pet.t;
        pet.act_check = pet.t;
        step(&mut pet, &mut rig, 2, (0, 0));
        assert_eq!(pet.activity, Some(Activity::Standing));
        for _ in 0..900 { step(&mut pet, &mut rig, 1, (0, 0)); if pet.activity.is_none() { break; } }
        assert_eq!(pet.sit_req, Some(0.0));
        assert_eq!(rig.current(T_BODY).unwrap().1, CASUAL.idle);
        // first run: the opening, answering every card; the profile comes out, her clothes come back
        rig.apply_outfit(&PAJAMAS);
        pet.idle(&mut rig);
        pet.start_setup(&mut rig, &rip, Some(12), "khongor", None);
        let (mut cards, mut texts, mut shows) = (vec![], vec![], std::collections::BTreeSet::new());
        for _ in 0..60 * 400 {
            step(&mut pet, &mut rig, 1, (0, 0));
            if let Some((t, _)) = pet.talk.bubble() { if texts.last() != Some(&t.to_owned()) { texts.push(t.to_owned()); } }
            if let Some((_, n)) = rig.current(T_BODY) { if n.starts_with("show_") { shows.insert(n); } }
            if let Some(c) = pet.card.take() {
                let a = match &c.card {
                    opening::Card::Text { number: false, .. } if !cards.iter().any(|x: &String| x.starts_with("name")) => "Mi{ra}".to_owned(),
                    opening::Card::Text { number: false, .. } => "Mira".to_owned(),
                    opening::Card::Text { number: true, .. } => if c.error.is_empty() { "200".into() } else { "30".into() },
                    opening::Card::Buttons(b) => b[0].1.clone(),
                    opening::Card::Birthday { .. } => "03-15".into(),
                };
                cards.push(format!("{}:{a}:{}", match c.card { opening::Card::Text { number: false, .. } => "name", opening::Card::Text { .. } => "age", opening::Card::Buttons(_) => "buttons", _ => "bday" }, c.error));
                pet.input(&mut rig, &v, Input::Card(a));
            }
            if !pet.setup_on() { break; }
        }
        eprintln!("cards {cards:?}\nshows {shows:?}\nlines {}", texts.len());
        for t in &texts { eprintln!("  {t}"); }
        assert!(!pet.setup_on());
        let p = pet.profile_out.take().expect("profile");
        assert_eq!(p["name"], "Mira");
        assert_eq!(p["age"], 30);
        assert_eq!(p["birthday"], "03-15");
        assert_eq!(p["gender"], "male");
        assert!(cards.iter().filter(|c| c.starts_with("buttons")).count() >= 5, "confirm, gender, three questions");
        assert_eq!(rig.outfit.name, "pajamas");
        assert!(shows.len() > 5);
        // dessert with its prop skin; skins back after; a 7-day milestone: confetti and her line
        rig.apply_outfit(&CASUAL);
        pet.idle(&mut rig);
        assert!(pet.prop_show(&mut rig, &["stand_casual_dessert_up", "stand_casual_dessert_idle"]));
        assert_eq!(rig.props, ["default/cake"]);
        for _ in 0..1200 { step(&mut pet, &mut rig, 1, (0, 0)); if !pet.busy { break; } }
        assert!(rig.props.is_empty());
        assert_eq!(rig.current(T_BODY).unwrap().1, CASUAL.idle);
        pet.talk.name = Some("Mira".into());
        pet.since_ms = Clock::now().ms - 7 * 86_400_000;
        pet.talk.mem.set_str("milestone", String::new());
        pet.milestone_at = pet.t;
        step(&mut pet, &mut rig, 2, (0, 0));
        assert_eq!(rig.current(T_BODY).unwrap().1, "stand_casual_clap");
        assert!(pet.talk.bubble().is_some_and(|(t, _)| !t.is_empty()), "milestone line");
        // Spotify starts: she sways, and keeps swaying past the clip's end while it plays; it stops: back to idle
        for _ in 0..1200 { step(&mut pet, &mut rig, 1, (0, 0)); if !pet.busy { break; } }
        pet.talk.dismiss();
        let song = Song { playing: true, title: "t".into(), artist: "a".into() };
        pet.on_music(&mut rig, Some(&song));
        assert_eq!(pet.activity, Some(Activity::Music));
        assert_eq!(rig.current(T_BODY).unwrap().1, "stand_casual_music");
        for _ in 0..1800 { step(&mut pet, &mut rig, 1, (0, 0)); }   // 30 s
        assert_eq!(pet.activity, Some(Activity::Music), "still vibing");
        assert_eq!(rig.current(T_BODY).unwrap().1, "stand_casual_music");
        pet.on_music(&mut rig, Some(&Song { playing: false, ..song }));
        for _ in 0..1800 { step(&mut pet, &mut rig, 1, (0, 0)); if pet.activity.is_none() { break; } }
        assert_eq!(pet.activity, None);
        // talk menu chips: topics, a sub-menu, then a topic she answers; a bubble action comes back on click
        pet.talk.stop();
        assert!(pet.talk.talk_menu(0), "talk menu");
        let top = pet.talk.chips().len();
        assert!(top > 0);
        let mut said = false;
        for _ in 0..4 {
            if pet.talk.chips().is_empty() { break; }
            let _ = pet.bubble_click(&mut rig, Some(0));
            if pet.talk.chain_on() { said = true; break; }
        }
        assert!(said, "a topic leads to her answer");
        pet.talk.stop();
        pet.talk.show_action("x", 0.0, "copy:ollama pull llama3.2");
        assert_eq!(pet.bubble_click(&mut rig, None).as_deref(), Some("copy:ollama pull llama3.2"));
        pet.claude_reply = "Claude said hi".into();
        pet.talk.show_action("done", 0.0, "reply");
        assert_eq!(pet.bubble_click(&mut rig, None), None);
        step(&mut pet, &mut rig, 2, (0, 0));
        assert_eq!(pet.talk.bubble().unwrap().0, "Claude said hi");
    }

    /// LILITH_RIP=<rip folder> cargo test -p lilith-app real_demo -- --ignored
    #[test]
    #[ignore]
    fn real_demo() {
        let rip = std::path::PathBuf::from(std::env::var("LILITH_RIP").expect("LILITH_RIP"));
        let mut rig = Rig::load(&rip, 1.0 / 16.0).unwrap();
        let mut pet = Pet::new(7, Talk::load(&rip, None, "en", 7));
        let (w, h) = (600.0, 800.0);
        let (zoom, cx, cy) = rig.camera(w, h);
        let v = View { x: 0, y: 0, w, h, zoom, cx, cy, dpi: 1.0 };
        pet.check_clock(&mut rig, 12);
        pet.demo_start(&mut rig, "tour");
        let (mut tucks, mut caps) = (vec![], 0);
        for _ in 0..(120 * 30) {
            rig.update(1.0 / 30.0);
            pet.tick(&mut rig, &v, (0, 0), 1.0 / 30.0);
            if let Some(t) = pet.tuck_req.take() { tucks.push(t); pet.tuck_start(&mut rig, t); pet.tuck_done(&mut rig, t, false); }
            if pet.talk.bubble().is_some_and(|b| b.0.starts_with("Lilith, a little")) { caps += 1; }
            if !pet.demo_on() { break; }
        }
        assert!(!pet.demo_on(), "tour should end within 2 min");
        assert_eq!(tucks, [true, false]);
        assert!(caps > 0);
        assert_eq!(rig.outfit.name, "casual");
        // reel: framed props poses, the skins swap per animation; a click-equivalent stop restores her
        pet.demo_start(&mut rig, "reel");
        let mut framed = false;
        for _ in 0..(200 * 30) {
            rig.update(1.0 / 30.0);
            pet.tick(&mut rig, &v, (0, 0), 1.0 / 30.0);
            if rig.frame.is_some() { framed = true; }
            if framed && !rig.props.is_empty() { break; }
        }
        assert!(framed, "some reel pose needs a wider frame");
        pet.demo_stop(&mut rig);
        assert!(!pet.demo_on() && rig.frame.is_none() && rig.props.is_empty());

        // debugger: the bubble names the animation with its chips; Next steps on, a jump goes there, Close ends it
        pet.demo_start(&mut rig, "debug");
        for _ in 0..10 { rig.update(1.0 / 30.0); pet.tick(&mut rig, &v, (0, 0), 1.0 / 30.0); }
        let first = pet.talk.bubble().unwrap().0.to_owned();
        assert!(first.starts_with("Animation 1/"), "{first}");
        let chips = pet.talk.chips().len();
        assert!(chips > 50, "{chips} chips");
        pet.bubble_click(&mut rig, Some(1));
        for _ in 0..10 { rig.update(1.0 / 30.0); pet.tick(&mut rig, &v, (0, 0), 1.0 / 30.0); }
        assert!(pet.talk.bubble().unwrap().0.starts_with("Animation 2/"));
        pet.bubble_click(&mut rig, Some(chips - 1));   // the last animation (a mouth)
        for _ in 0..(5 * 30) { rig.update(1.0 / 30.0); pet.tick(&mut rig, &v, (0, 0), 1.0 / 30.0); }
        let last = pet.talk.bubble().unwrap().0.to_owned();
        assert!(last.contains("talk_") && pet.demo_on(), "{last}");   // manual mode keeps replaying, never ends
        pet.bubble_click(&mut rig, Some(4));
        assert!(!pet.demo_on());
        // a standing action while she sits on a window: she swings her legs there instead of breaking the pose
        pet.activity = Some(Activity::Sit);
        let _ = rig.ctl.animation_state.set_animation_by_name(T_BODY, "sit_casual_idle", true);
        pet.play(&mut rig, "stand_casual_shy_giggle");
        assert_eq!(rig.current(T_BODY).map(|c| c.1.to_owned()).as_deref(), Some("sit_casual_shake_leg"));
    }

    /// A second load (size / quality change reloads) must find its pages again: it once loaded 0/31 and she vanished.
    /// Page slots are process-wide (one rig at a time in the app): run the real_ tests with --test-threads=1.
    #[test]
    #[ignore]
    fn real_reload() {
        let rip = std::path::PathBuf::from(std::env::var("LILITH_RIP").expect("LILITH_RIP"));
        let a = Rig::load(&rip, 1.0 / 16.0).unwrap();
        let first = a.pages.iter().filter(|p| p.is_some()).count();
        drop(a);
        let b = Rig::load(&rip, 1.0 / 8.0).unwrap();
        assert!(first > 0);
        assert_eq!(b.pages.iter().filter(|p| p.is_some()).count(), first);
    }
}
