//! Demo / showcase mode for recording (demo.js): the feature tour (~1 min) walks through what she does, the
//! animation reel plays every animation in the rig with a caption. A click on her or "Stop demo" ends it.
//! The animation debugger holds one animation at a time (raw name, n/total, length) with Prev / Next / Replay /
//! Auto chips and every animation as a scrollable chip list to jump to.
//! A child of pet: it drives the pet directly.
use super::*;
use std::collections::VecDeque;

enum Step {
    Cap(String, f64),                 // caption, shown ms (0: until replaced); waits min(ms, 1.8 s)
    Say,                              // one of her voice lines
    Once(&'static str),               // a one-shot body animation, waits for its end
    Loop(String, f64, usize),         // loop on a track for s seconds
    Empty(usize),                     // clear a track (0.2 s mix)
    Think,                            // thinking pose, then her idle
    Stream(&'static str),             // a chat reply typed word by word
    Claude(serde_json::Value, f64),   // a Claude Code hook event, then wait s
    Wear(&'static Outfit),
    Tuck(bool, f64),
    Drop(f64),                        // lift her and let go (gravity, landing on a window), then wait s
    Pose(String, usize, usize),       // reel: one animation as authored, framed, captioned "n/total"
    Unframe,
    Reset,                            // reel: setup pose, casual, idle
}

pub struct Demo { q: VecDeque<Step>, until: f64, entry: Option<usize>, words: VecDeque<String>, word_at: f64, prev: &'static Outfit, dbg: Option<Dbg> }

/// The debugger: every animation, the one shown, and whether it steps on by itself.
struct Dbg { names: Vec<String>, i: usize, auto: bool }
const DBG_CTRL: usize = 5;   // chips before the animation list: prev, next, replay, auto, close

/// Every animation in debugger order: the reel's body order, then faces, then mouths.
fn debug_names(rig: &Rig) -> Vec<String> {
    let mut v: Vec<String> = reel(rig).into_iter().filter_map(|s| if let Step::Pose(n, ..) = s { Some(n) } else { None }).collect();
    let all: Vec<String> = rig.data.animations().map(|a| a.name().to_owned()).collect();
    v.extend(all.iter().filter(|n| n.starts_with("emoji_")).cloned());
    v.extend(all.iter().filter(|n| n.starts_with("talk_")).cloned());
    v
}

/// The steps that show animation n: body ones as the reel frames them, faces and mouths over her idle.
fn debug_steps(n: &str, i: usize, total: usize) -> Vec<Step> {
    let track = if n.starts_with("emoji_") { Some(T_FACE) } else if n.starts_with("talk_") { Some(T_MOUTH) } else { None };
    match track {
        None => vec![Step::Pose(n.to_owned(), i + 1, total)],
        Some(t) => vec![Step::Unframe, Step::Reset, Step::Loop(n.to_owned(), 3.0, t)],
    }
}

/// "stand_casual_shy_giggle" -> "Shy giggle"
fn title(n: &str) -> String {
    let mut s = n;
    for p in ["stand_", "sit_", "lie_", "sleep_", "left_", "right_"] { if let Some(r) = s.strip_prefix(p) { s = r; break; } }
    for p in ["casual_", "pajamas_"] { if let Some(r) = s.strip_prefix(p) { s = r; break; } }
    let s = s.replace('_', " ");
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

fn pajama_anim(n: &str) -> bool { n.contains("pajamas") || n.starts_with("sleep_") || n.starts_with("lie_") }

/// demo.js skinsFor: the props an animation needs on top of its outfit.
fn props_for(n: &str) -> Vec<&'static str> {
    let mut p = vec![];
    if n.contains("sofa") { p.push("default/sofa"); }
    if n.starts_with("sleep_") || n.contains("blanket") { p.push("default/bedding"); }
    if n.contains("cake") || n.contains("dessert") { p.push("default/cake"); }
    if n.starts_with("show_") || n.contains("confetti") { p.push("default/birthday"); }
    p
}

fn tour() -> Vec<Step> {
    use Step::*;
    let cap = |t: &str, ms: f64| Cap(t.to_owned(), ms);
    let ev = |v: serde_json::Value, s: f64| Claude(v, s);
    let mut v = vec![cap("Lilith, a little companion for your desktop", 3000.0), Say, Once(CASUAL.greet),
        cap("Click her: she reacts, in her own voice", 2200.0), Say, Once("stand_casual_shy_giggle"), Say, Once("stand_casual_lazy_wave"),
        cap("Lots of moods", 1500.0), Loop(CASUAL.idle.to_owned(), 0.0, T_BODY)];
    for e in ["emoji_smile_2", "emoji_surprise_1", "emoji_angry_1", "emoji_sad_1"] { v.push(Loop(e.to_owned(), 0.7, T_FACE)); }
    v.extend([Empty(T_FACE),
        cap("Talk to her: runs locally with Ollama", 2000.0), Think, Stream("Hmm~ keep you company while you work? Fine. Only because you asked nicely."),
        cap("Keeps an eye on Claude Code", 2000.0),
        ev(serde_json::json!({"hook_event_name": "UserPromptSubmit", "prompt": "add a dark mode toggle", "demo": true}), 2.0),
        ev(serde_json::json!({"hook_event_name": "PreToolUse", "tool_name": "Edit", "tool_input": {"file_path": "src/theme.ts"}, "demo": true}), 1.8),
        ev(serde_json::json!({"hook_event_name": "Notification", "message": "Claude needs your permission to use Bash", "demo": true}), 2.2),
        ev(serde_json::json!({"hook_event_name": "Stop", "last_assistant_message": "x", "demo": true}), 0.0),
        Stream("Claude added dark mode and the tests pass~"),
        cap("Drop her: gravity, and she lands on windows", 2000.0), Drop(3.5),
        cap("Outfits", 1200.0), Wear(&PAJAMAS), Once("stand_pajamas_tsundere"), Wear(&CASUAL),
        cap("Ctrl+Alt+C: she hides and peeks from the corner", 2200.0), Tuck(true, 3.5), Tuck(false, 1.8),
        cap("Free fan project", 3000.0), Once("stand_casual_lazy_wave")]);
    v
}

fn reel(rig: &Rig) -> Vec<Step> {
    use Step::*;
    let all: Vec<String> = rig.data.animations().map(|a| a.name().to_owned()).collect();
    let mut body: Vec<&String> = all.iter().filter(|n| !n.starts_with("emoji_") && !n.starts_with("talk_")).collect();
    // casual first, then pajamas, then props; walking last (it slides the rig sideways)
    let rank = |n: &str| if n.contains("walk") { 4 } else if n.contains("sofa") || n.contains("cake") || n.contains("dessert") || n.starts_with("show_") { 2 } else if pajama_anim(n) { 1 } else { 0 };
    body.sort_by(|a, b| rank(a).cmp(&rank(b)).then(a.cmp(b)));
    let total = body.len();
    let mut v: Vec<Step> = body.into_iter().enumerate().map(|(i, n)| Pose(n.clone(), i + 1, total)).collect();
    v.extend([Unframe, Reset]);
    let faces: Vec<&String> = all.iter().filter(|n| n.starts_with("emoji_")).collect();
    for (k, n) in faces.iter().enumerate() {
        v.push(Cap(format!("Expression: {}   {}/{}", title(&n["emoji_".len()..]), k + 1, faces.len()), 0.0));
        v.push(Loop((*n).clone(), 1.3, T_FACE));
    }
    for n in all.iter().filter(|n| n.starts_with("talk_")) {
        v.push(Cap(format!("Talking: {}", title(&n["talk_".len()..])), 0.0));
        v.push(Loop(n.clone(), 2.5, T_MOUTH));
    }
    v.push(Empty(T_MOUTH));
    v
}

impl Pet {
    pub fn demo_on(&self) -> bool { self.demo.is_some() }

    /// kind: "tour", "reel" or "debug" (the animation debugger).
    pub fn demo_start(&mut self, rig: &mut Rig, kind: &str) {
        let reel_mode = kind != "tour";
        if self.demo.is_some() { self.demo_stop(rig); }
        if self.setup.is_some() { return; }
        self.walk = None;
        self.end_activity(rig);
        if self.patting { self.stop_pat(rig); }
        if self.sulking { self.end_sulk(rig, false); }
        self.then = None;
        self.busy = true;
        self.talk.stop();
        let dbg = (kind == "debug").then(|| Dbg { names: debug_names(rig), i: 0, auto: false });
        let mut q: VecDeque<Step> = match &dbg { Some(_) => VecDeque::new(), None => if reel_mode { reel(rig) } else { tour() }.into() };
        if self.tucked { q.push_front(Step::Tuck(false, 1.5)); }   // she comes out first
        if !reel_mode { rig.apply_outfit(&CASUAL); rig.ctl.animation_state.set_empty_animation(T_FACE, 0.0); }
        self.demo = Some(Demo { q, until: 0.0, entry: None, words: VecDeque::new(), word_at: 0.0, prev: rig.outfit, dbg });
        crate::log_line(&format!("demo {kind}"));
    }

    /// Clicked mid-demo or "Stop demo": back in what she wore before.
    pub fn demo_stop(&mut self, rig: &mut Rig) {
        let Some(d) = self.demo.take() else { return };
        if self.tucked { self.tuck_req = Some(false); }
        if rig.frame.take().is_some() { self.frame_dirty = true; }
        self.talk.stop();
        Self::mouth(rig, false);
        rig.ctl.animation_state.clear_tracks();
        rig.ctl.skeleton.set_to_setup_pose();   // nothing from the reel's last pose carries over
        rig.props.clear();
        rig.apply_outfit(d.prev);
        self.idle(rig);
        crate::log_line("demo done");
    }

    pub(super) fn demo_tick(&mut self, rig: &mut Rig) {
        let Some(mut d) = self.demo.take() else { return };
        loop {
            if !d.words.is_empty() {
                if self.t < d.word_at { break; }
                let w = d.words.pop_front().unwrap();
                self.chat_token(&w);
                d.word_at = self.t + 0.09 + self.rand() * 0.08;
                if d.words.is_empty() { self.chat_end(rig); d.until = self.t + 1.5; }
                break;
            }
            if self.t < d.until { break; }
            if let Some(e) = d.entry {
                if rig.current(T_BODY).is_some_and(|(c, _)| c == e) && !rig.finished(e) { break; }
                d.entry = None;
            }
            if d.q.is_empty() {
                let Some(g) = d.dbg.as_mut() else { self.demo = Some(d); self.demo_stop(rig); return; };
                // the debugger: auto steps on (and stops at the end), otherwise the same animation plays again
                if g.auto { g.i += 1; if g.i == g.names.len() { g.i -= 1; g.auto = false; } }
                Self::debug_show(&mut self.talk, &mut d, rig);
            }
            let Some(step) = d.q.pop_front() else { break };
            match step {
                Step::Cap(t, ms) => { self.talk.show(&t, ms); d.until = self.t + if ms > 0.0 { (ms / 1000.0).min(1.8) } else { 0.0 }; }
                Step::Say => { self.talk.say_line(Filter::Any); }
                Step::Once(a) => { self.busy = true; d.entry = rig.play(a, false); }
                Step::Loop(a, s, track) => { let _ = rig.ctl.animation_state.set_animation_by_name(track, &a, true); d.until = self.t + s; }
                Step::Empty(track) => { rig.ctl.animation_state.set_empty_animation(track, 0.2); }
                Step::Think => {
                    if rig.play("stand_casual_think", false).is_some() { let _ = rig.ctl.animation_state.add_animation_by_name(T_BODY, CASUAL.idle, true, 0.0); }
                }
                Step::Stream(text) => {
                    self.streamed.clear();
                    self.talk.show("…", 0.0);
                    Self::mouth(rig, true);
                    d.words = text.split_inclusive(' ').map(str::to_owned).collect();
                    d.word_at = self.t + 0.3;
                }
                Step::Claude(e, s) => { self.busy = false; self.on_claude(rig, &e); d.until = self.t + s; }
                Step::Wear(o) => rig.apply_outfit(o),
                Step::Tuck(on, s) => { self.tuck_req = Some(on); d.until = self.t + s; }
                Step::Drop(s) => { self.drop_req = true; d.until = self.t + s; }
                Step::Pose(n, i, total) => {
                    // each pose exactly as authored: no blend from the last one (stray hands), no leftover root offset
                    rig.ctl.animation_state.clear_tracks();
                    rig.ctl.skeleton.set_to_setup_pose();
                    rig.props = props_for(&n);
                    rig.apply_outfit(if pajama_anim(&n) { &PAJAMAS } else { &CASUAL });
                    let f = rig.bounds_of(&[n.as_str()], None);
                    if f != rig.frame { rig.frame = f; self.frame_dirty = true; }
                    if d.dbg.is_none() { self.talk.show(&format!("{}   {i}/{total}", title(&n)), 0.0); }
                    if rig.duration(&n) < 1.5 {
                        let _ = rig.ctl.animation_state.set_animation_by_name(T_BODY, &n, true);
                        d.until = self.t + 2.0;
                    } else if let Some(e) = rig.play(&n, false) {
                        rig.set_mix_duration(e, 0.0);
                        d.entry = Some(e);
                        d.until = self.t + 0.25;   // the window reframes first
                    }
                }
                Step::Unframe => { if rig.frame.take().is_some() { self.frame_dirty = true; d.until = self.t + 0.25; } }
                Step::Reset => {
                    rig.ctl.animation_state.clear_tracks();
                    rig.ctl.skeleton.set_to_setup_pose();
                    rig.props.clear();
                    rig.apply_outfit(&CASUAL);
                    let _ = rig.ctl.animation_state.set_animation_by_name(T_BODY, CASUAL.idle, true);
                }
            }
        }
        self.demo = Some(d);
    }

    /// Queue the debugger's current animation and put up its bubble.
    fn debug_show(talk: &mut crate::talk::Talk, d: &mut Demo, rig: &Rig) {
        let Some(g) = d.dbg.as_ref() else { return };
        let n = &g.names[g.i];
        d.q.extend(debug_steps(n, g.i, g.names.len()));
        let mut labels: Vec<String> = ["◀ Prev", "Next ▶", "⟳ Replay", if g.auto { "⏸ Stop auto" } else { "▶ Auto-play all" }, "✕ Close"].map(str::to_owned).into();
        labels.extend(g.names.iter().enumerate().map(|(k, m)| if k == g.i { format!("● {m}") } else { m.clone() }));
        talk.debug_bar(&format!("Animation {}/{}: {n}  ({:.1} s)", g.i + 1, g.names.len(), rig.duration(n)), &labels);
    }

    /// A debugger chip: 0 prev, 1 next, 2 replay, 3 auto on/off, 4 close, then jump to animation k - 5.
    pub fn debug_cmd(&mut self, rig: &mut Rig, k: usize) {
        let Some(mut d) = self.demo.take() else { return };
        let Some(g) = d.dbg.as_mut() else { self.demo = Some(d); return };
        let n = g.names.len();
        match k {
            0 => { g.i = (g.i + n - 1) % n; g.auto = false; }
            1 => { g.i = (g.i + 1) % n; g.auto = false; }
            2 => {}
            3 => g.auto = !g.auto,
            4 => { self.demo = Some(d); self.demo_stop(rig); return; }
            _ => { g.i = (k - DBG_CTRL).min(n - 1); g.auto = false; }
        }
        crate::log_line(&format!("debug anim {}", g.names[g.i]));
        d.q.clear();
        d.entry = None;
        d.until = 0.0;
        Self::debug_show(&mut self.talk, &mut d, rig);
        self.demo = Some(d);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn titles_and_props() {
        assert_eq!(title("stand_casual_shy_giggle"), "Shy giggle");
        assert_eq!(title("sleep_pajamas_idle"), "Idle");
        assert_eq!(props_for("sit_casual_sofa_idle"), ["default/sofa"]);
        assert_eq!(props_for("sleep_pajamas_cover_blanket"), ["default/bedding"]);
        assert!(pajama_anim("lie_pajamas_idle") && !pajama_anim("stand_casual_idle"));
    }
}
