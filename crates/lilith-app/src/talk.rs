//! What she says: game dialogue nodes and lines in her bubble with their voice clips (dialogue.js fire/runNode,
//! life.js sayLine/show), her mood (alive.js) and memory. The pet applies the expression/action a node asks for.
use crate::audio::Audio;
use lilith_life::dialogue::{Clock, Ctx, Graph, Memory, Play};
use lilith_life::lines::{resolve, Filter, Lines, Vars};
use lilith_life::mood::Mood;
use lilith_life::{i18n, Rng};
use std::path::{Path, PathBuf};

/// What a spoken node wants from the body: an action suffix (dialogue.js ACT) and an expression.
#[derive(Debug, Default)]
pub struct Said { pub act: Option<&'static str>, pub emo: String }

struct Shown { text: String, at: f64, until: Option<f64>, action: Option<String>, chips: Vec<(String, Chip)> }

/// A chip in her bubble (dialogue.js chips): your reply to her line, or a talk-menu topic (a player line id).
#[derive(Clone, Debug)]
pub enum Chip { Reply(i64), Topic(i64), Answer(u16, String) }

/// What a chip click asks the pet to do.
pub enum Picked { Said(Said), Music, Answer(u16, String), Nothing }

pub struct Talk {
    pub lines: Lines,
    graph: Option<Graph>,
    pub mem: Memory,
    pub mood: Mood,
    pub rng: Rng,
    pub audio: Audio,
    rip: PathBuf,
    pub lang: String,
    pub voice: String,            // jp | cn | off (settings "voice")
    pub name: Option<String>,     // profile name; "you" when unknown
    pub adult: bool,
    pub chatter: String,          // chatty | normal | quiet
    pub song: Option<String>,
    shown: Option<Shown>,
    chain: Option<(Play, f64)>,   // node playing and when what follows it is due
    t: f64,
}

pub const HEADPAT_LINES: &[i64] = &[1000320, 1000321, 1000325, 1000332, 2100164];
pub const GREET_IDS: &[i64] = &[1000039, 1000174, 1000202, 1000230, 1000323, 1000413, 1000440, 1000444, 1000513, 2101008, 2200012, 2200014];
pub const POKE_WARN: &[i64] = &[1000319];
pub const HMPH: &[i64] = &[200346];
pub const MAKE_UP: &[i64] = &[1000320, 1000321];

impl Talk {
    /// data: %LOCALAPPDATA%\LilithRust (memory.json, mood.json); None keeps everything in memory (tests).
    pub fn load(rip: &Path, data: Option<&Path>, lang: &str, seed: u64) -> Talk {
        let now = Clock::now().ms;
        let mem = Memory::load(data.map(|d| d.join("memory.json")), now);
        let mood = Mood::load(data.map(|d| d.join("mood.json")), now, mem.absence);
        Talk { lines: Lines::load(rip, lang), graph: Graph::load(rip), mem, mood, rng: Rng(seed | 1), audio: Audio::new(), rip: rip.to_owned(),
            lang: lang.to_owned(), voice: "jp".into(), name: None, adult: true, chatter: "normal".into(), song: None, shown: None, chain: None, t: 0.0 }
    }

    pub fn chain_on(&self) -> bool { self.chain.is_some() }
    pub fn tr(&self, key: &str) -> String { i18n::t(&self.lang, key, &[]) }

    /// life.js talkRate: how often she starts talking on her own.
    pub fn rate(&self) -> f64 {
        (match self.chatter.as_str() { "chatty" => 1.8, "quiet" => 0.15, _ => 1.0 }) * self.mood.rate(Clock::now().ms)
    }

    fn vars(&self) -> Vars {
        let now = chrono::Local::now();
        Vars { name: self.name.clone().unwrap_or_else(|| self.tr("you")), time: now.format("%H:%M").to_string(),
            date: now.format("%B %-d").to_string(), weekday: now.format("%A").to_string(), song: self.song.clone() }   // shortcut: English date words for every language
    }

    /// pet.js show(): the bubble for ms (0 = until replaced).
    pub fn show(&mut self, text: &str, ms: f64) {
        self.shown = Some(Shown { text: text.to_owned(), at: self.t, until: (ms > 0.0).then_some(self.t + ms / 1000.0), action: None, chips: vec![] });
    }
    /// main.js notice(..., { action }): a click on the bubble does it (reply | copy:<text> | open:<url> | file:<path> | dismiss).
    pub fn show_action(&mut self, text: &str, ms: f64, action: &str) {
        self.show(text, ms);
        if let Some(s) = self.shown.as_mut() { s.action = Some(action.to_owned()); }
    }
    /// The bubble's click action and its chips' labels (gfx draws them, win.rs hit-tests them).
    pub fn action(&self) -> Option<&str> { self.shown.as_ref().filter(|s| s.chips.is_empty()).and_then(|s| s.action.as_deref()) }
    pub fn chips(&self) -> Vec<&str> { self.shown.as_ref().map_or(vec![], |s| s.chips.iter().map(|c| c.0.as_str()).collect()) }
    /// A bubble click without a chip: it closes (pet.js bubble click), returning its action.
    pub fn click(&mut self) -> Option<String> {
        let s = self.shown.as_mut().filter(|s| s.chips.is_empty())?;
        s.until = Some(self.t);
        s.action.take()
    }

    fn player_text(&self, id: i64, english: bool) -> Option<String> {
        let g = self.graph.as_ref()?;
        let p = g.players.iter().find(|p| p.id == id)?;
        let l = self.lines.by_id.get(&p.line)?;
        Some(resolve(if english && !l.en.is_empty() { &l.en } else { &l.text }, &self.vars()))
    }

    /// dialogue.js talkMenu: the game's topics as chips ("Talk about my feelings" -> ...). false when there are none.
    pub fn talk_menu(&mut self, group: i64) -> bool {
        let Some(g) = self.graph.as_ref() else { return false };
        let x = Ctx { lines: &self.lines, clock: Clock::now(), adult: self.adult, song: self.song.is_some() };
        let items: Vec<i64> = g.players.iter().filter(|p| p.group == group && self.lines.by_id.contains_key(&p.line)).filter(|p| {
            g.players.iter().any(|k| k.group == p.id) || p.ps.iter().any(|s| s == "open_music")
                || { let st: Vec<&str> = p.ps.iter().map(String::as_str).filter(|s| *s != "Menu").collect(); !st.is_empty() && !g.candidates("PlayerInitiated", Some(&st), &self.mem, &x).is_empty() }
        }).map(|p| p.id).collect();
        let chips: Vec<(String, Chip)> = items.into_iter().filter_map(|id| Some((self.player_text(id, false)?, Chip::Topic(id)))).collect();
        if chips.is_empty() { return false; }
        self.chain = None;
        let t = if group == 0 { self.tr("talk.pick") } else { "…".into() };
        self.show(&t, 45_000.0);
        if let Some(s) = self.shown.as_mut() { s.chips = chips; }
        true
    }

    /// lilith-mcp lilith_ask: Claude's question with your choices as chips (2 minutes, like the tool waits).
    pub fn ask(&mut self, question: &str, choices: &[String], port: u16) {
        self.chain = None;
        self.show(question, 120_000.0);
        if let Some(s) = self.shown.as_mut() { s.chips = choices.iter().map(|c| (c.clone(), Chip::Answer(port, c.clone()))).collect(); }
    }

    /// A chip was clicked.
    pub fn pick(&mut self, i: usize) -> Picked {
        let Some((_, c)) = self.shown.as_mut().and_then(|s| s.chips.get(i).cloned()) else { return Picked::Nothing };
        if let Some(s) = self.shown.as_mut() { s.chips.clear(); s.until = Some(self.t); }
        match c {
            Chip::Reply(next) => {
                let Some(g) = self.graph.as_ref() else { return Picked::Nothing };
                if !g.by_id.contains_key(&next) { return Picked::Nothing; }
                let x = Ctx { lines: &self.lines, clock: Clock::now(), adult: self.adult, song: self.song.is_some() };
                let p = g.run(next, &mut self.mem, &x);
                Picked::Said(self.run(p))
            }
            Chip::Answer(port, a) => Picked::Answer(port, a),
            Chip::Topic(id) => {
                let Some(g) = self.graph.as_ref() else { return Picked::Nothing };
                let Some(p) = g.players.iter().find(|p| p.id == id).cloned() else { return Picked::Nothing };
                if g.players.iter().any(|k| k.group == id) { self.talk_menu(id); return Picked::Nothing; }
                if p.ps.iter().any(|s| s == "open_music") { return Picked::Music; }
                let st: Vec<&str> = p.ps.iter().map(String::as_str).filter(|s| *s != "Menu").collect();
                self.fire("PlayerInitiated", Some(&st), true).map_or(Picked::Nothing, Picked::Said)
            }
        }
    }
    pub fn show_default(&mut self, text: &str) { let ms = (text.chars().count() as f64 * 80.0).max(3000.0); self.show(text, ms); }

    /// The bubble now: text and opacity (0.25 s fade in and out like the CSS transition).
    /// The text on show, even on its first frame (bubble() is None while opacity is still 0).
    pub fn shown_text(&self) -> Option<&str> { self.shown.as_ref().map(|s| s.text.as_str()) }
    pub fn bubble(&self) -> Option<(&str, f32)> {
        let s = self.shown.as_ref()?;
        let fade_in = ((self.t - s.at) / 0.25).min(1.0);
        let fade_out = s.until.map_or(1.0, |u| ((u + 0.25 - self.t) / 0.25).min(1.0));
        let o = fade_in.min(fade_out);
        (o > 0.0).then_some((s.text.as_str(), o as f32))
    }

    /// dialogue.js fire(trigger): Some when a node played. Some(default) also when she's already talking and the
    /// trigger is a touch (it counts as handled, no fallback line on top).
    pub fn fire(&mut self, trig: &str, states: Option<&[&str]>, force: bool) -> Option<Said> {
        let touch = trig.starts_with("Touch") || trig == "DoubleClick";
        if (self.chain.is_some() && !force) || self.audio.speaking() { return touch.then(Said::default); }
        let graph = self.graph.as_ref()?;
        let x = Ctx { lines: &self.lines, clock: Clock::now(), adult: self.adult, song: self.song.is_some() };
        let p = graph.fire(trig, states, &mut self.mem, &x, &mut self.rng)?;
        Some(self.run(p))
    }

    fn run(&mut self, p: Play) -> Said {
        let mut ms = p.ms;
        if let Some(id) = p.line {
            let text = resolve(&self.lines.by_id[&id].text, &self.vars());
            ms = ms.max(text.chars().count() as f64 * 70.0);
            if let Some(v) = self.lines.voice(&p.voice_sound, &self.voice) {
                if let Some(secs) = self.audio.play(&v, true) { ms = ms.max(secs * 1000.0 + 150.0); }
            }
            self.show(&text, if p.replies.is_empty() { ms + 1500.0 } else { 0.0 });
        }
        let said = Said { act: p.act, emo: p.emo.clone() };
        self.chain = Some((p, self.t + ms / 1000.0));
        said
    }

    /// One of these nodes if any is sayable now (alive.js comeback lines), else None.
    pub fn fire_ids(&mut self, ids: &[i64]) -> Option<Said> {
        if self.chain.is_some() || self.audio.speaking() { return None; }
        let graph = self.graph.as_ref()?;
        let x = Ctx { lines: &self.lines, clock: Clock::now(), adult: self.adult, song: self.song.is_some() };
        let p = graph.fire_ids(ids, &mut self.mem, &x, &mut self.rng)?;
        Some(self.run(p))
    }

    /// life.js sayLine(filter): a voiced line in her bubble. false when nothing fits or she's mid-sentence.
    pub fn say_line(&mut self, filter: Filter) -> bool {
        if self.chain.is_some() || self.audio.speaking() || self.lines.is_empty() { return false; }
        let c = Clock::now();
        let Some(l) = self.lines.say_line(filter, c.hour, c.weekday, self.song.is_some(), &self.voice, &mut self.rng) else { return false };
        let (text, sound) = (resolve(&l.text, &self.vars()), l.sound_id.clone());
        self.show_default(&text);
        if let Some(v) = self.lines.voice(&sound, &self.voice) { self.audio.play(&v, true); }
        true
    }

    /// One game line by id, outside the graph (dialogue.js sayId: app-awareness lines have no node).
    pub fn say_id(&mut self, id: i64) -> bool {
        let Some(l) = self.lines.by_id.get(&id) else { return false };
        let (text, sound) = (resolve(&l.text, &self.vars()), l.sound_id.clone());
        self.show_default(&text);
        if let Some(v) = self.lines.voice(&sound, &self.voice) { self.audio.play(&v, true); }
        true
    }

    pub fn has_voice(&self, id: i64) -> bool { self.lines.by_id.get(&id).is_some_and(|l| self.lines.voice(&l.sound_id, &self.voice).is_some()) }
    /// say_id, but the bubble stays until the next one (the opening's cues).
    pub fn say_id_sticky(&mut self, id: i64) -> bool {
        let Some(l) = self.lines.by_id.get(&id) else { return false };
        let (text, sound) = (resolve(&l.text, &self.vars()), l.sound_id.clone());
        self.show(&text, 0.0);
        if let Some(v) = self.lines.voice(&sound, &self.voice) { self.audio.play(&v, true); }
        true
    }
    /// A clip from sfx/ spoken (her mouth), e.g. the opening's hello takes.
    pub fn speak_clip(&mut self, name: &str) { let p = self.rip.join("sfx").join(format!("{name}.wav")); if p.exists() { self.audio.play(&p, true); } }

    /// The game's hello clip (sfx/LillthSayHello_N.wav), in her voice language.
    pub fn hello_clip(&mut self) {
        let n: &[u32] = if self.voice == "cn" { &[1, 2, 4, 5, 7, 10, 12] } else { &[8, 9, 11, 13] };
        if let Some(&k) = self.rng.pick(n) { let p = self.rip.join("sfx").join(format!("LillthSayHello_{k}.wav")); self.audio.play(&p, true); }
    }

    /// An animation's own sound effect (life.js ANIM_CLIP / rig audio events); never over a spoken line.
    pub fn sfx(&mut self, name: &str) { let p = self.rip.join("sfx").join(format!("{name}.wav")); if p.exists() { self.audio.play(&p, false); } }

    /// Advance time; returns what the next node of a chain wants when it starts.
    pub fn tick(&mut self, dt: f64) -> Option<Said> {
        self.t += dt;
        if self.shown.as_ref().is_some_and(|s| s.until.is_some_and(|u| self.t > u + 0.3)) { self.shown = None; }
        let due = self.chain.as_ref().is_some_and(|(_, at)| self.t >= *at);
        if !due { return None; }
        let (p, _) = self.chain.take().unwrap();
        if !p.replies.is_empty() {
            // dialogue.js offerReplies: your answers as chips; no answer in 45 s and she lets it go
            let chips: Vec<(String, Chip)> = p.replies.iter().filter_map(|r| Some((self.player_text(r.pl, true)?, Chip::Reply(r.next)))).collect();
            if let Some(s) = self.shown.as_mut() { s.until = Some(self.t + if chips.is_empty() { 4.0 } else { 45.0 }); s.chips = chips; }
            return None;
        }
        let next = p.next?;
        let graph = self.graph.as_ref()?;
        let x = Ctx { lines: &self.lines, clock: Clock::now(), adult: self.adult, song: self.song.is_some() };
        let np = graph.run(next, &mut self.mem, &x);
        Some(self.run(np))
    }

    pub fn stop(&mut self) { self.chain = None; }

    /// A streamed reply growing in a bubble that stays up (no fade-in restart per token).
    pub fn stream(&mut self, text: &str) {
        match self.shown.as_mut().filter(|s| s.until.is_none()) { Some(s) => s.text = text.to_owned(), None => self.show(text, 0.0) }
    }

    /// A bubble that stays until clicked (Claude needs you) fades out on a click on her.
    pub fn dismiss(&mut self) { if let Some(s) = self.shown.as_mut().filter(|s| s.until.is_none()) { s.until = Some(self.t); } }

    /// A voiced line that fits now, voice only, to get your attention (pet.js Notification).
    pub fn attention_voice(&mut self) {
        if self.audio.speaking() || self.lines.is_empty() { return; }
        let c = Clock::now();
        let Some(l) = self.lines.say_line(Filter::Any, c.hour, c.weekday, self.song.is_some(), &self.voice, &mut self.rng) else { return };
        let sound = l.sound_id.clone();
        if let Some(v) = self.lines.voice(&sound, &self.voice) { self.audio.play(&v, true); }
    }
}
