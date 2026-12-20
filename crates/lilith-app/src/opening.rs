//! First run (setup.js): the game's opening performance (dialogue/opening.json). She drops in, comments on your
//! desktop, asks your name, age, gender and birthday on a card under her, answers your questions, all with the
//! opening's own show_* gestures. Re-run from the tray (About you). A child of pet: it drives the pet directly.
use super::*;
use std::collections::{HashMap, VecDeque};

/// What the card under her shows; win.rs draws it and answers with Input::Card.
#[derive(Clone, Debug, PartialEq)]
pub enum Card {
    Text { number: bool, placeholder: String, value: String, skip: bool },
    Buttons(Vec<(String, String)>),   // (label, answer); the first is the default (Enter)
    Birthday { month: u32, day: u32 },
}
#[derive(Clone, Debug, PartialEq)]
pub struct CardReq { pub card: Card, pub error: String, pub ok: String, pub skip: String }

#[derive(Clone, Copy, Debug)]
enum Step { Cue(&'static str), AskLang, AskName, ConfirmName, AskAge, AskGender, AskBirthday, Questions, AskQuestion, Save, End }

const GENDERS: [&str; 4] = ["male", "female", "nonbinary", "unsaid"];
// the same lines in the dialogue table (both voice takes): her voice and bubble always match
const OP_LINE: &[(&str, i64)] = &[("intro_2", 100002), ("name_confirm", 100003), ("name_reenter", 100014), ("post_1", 100004), ("post_2", 100005), ("post_3", 100006),
    ("q_prompt_first", 100007), ("ans_who_1", 100008), ("ans_who_2", 100009), ("ans_whyhere", 100010), ("ans_whycansee", 100011), ("ending", 100012), ("q_prompt_more", 100013)];
const QUESTIONS: [(&str, &[&str]); 3] = [("q_whoareyou", &["ans_who_1", "ans_who_2"]), ("q_whyhere", &["ans_whyhere"]), ("q_whycansee", &["ans_whycansee"])];

pub struct Opening(HashMap<String, serde_json::Value>);
impl Opening {
    pub fn load(rip: &std::path::Path) -> Opening {
        let v: Vec<serde_json::Value> = std::fs::read(rip.join("dialogue").join("opening.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Opening(v.into_iter().filter_map(|e| Some((e["key"].as_str()?.to_owned(), e))).collect())
    }
    fn get(&self, key: &str, field: &str) -> Option<String> { self.0.get(key)?.get(field)?.as_str().filter(|s| !s.is_empty()).map(str::to_owned) }
    /// setup.js opText: your choices (opt_ / q_) in English like every menu, her lines in her language.
    pub fn text(&self, key: &str, lang: &str) -> Option<String> {
        if key.starts_with("opt_") || key.starts_with("q_") { return self.get(key, "en"); }
        let l = if lang == "zh-Hant" { "zh-HK" } else { lang };
        self.get(key, l).or_else(|| self.get(key, "en"))
    }
}

struct CueRun { entry: Option<usize>, said: bool, text: String, line: Option<i64>, clip: Option<String>, t0: f64, min: f64, over: bool }

pub(super) struct SetupRun {
    op: Opening,
    steps: VecDeque<Step>,
    cue: Option<CueRun>,
    asked: Option<Step>,
    draft: serde_json::Map<String, serde_json::Value>,
    questions: Vec<usize>,
    first_q: bool,
    user: String,
    outfit: &'static Outfit,
    rerun: bool,
}

/// setup.js DESK: how her first look at your desktop goes (shortcut there too: thresholds guessed).
fn desk_key(n: usize) -> &'static str { if n <= 6 { "desk_clean" } else if n <= 20 { "desk_ok" } else if n <= 40 { "desk_messy" } else { "desk_chaos" } }

fn ui(k: &str) -> String { i18n::t("en", k, &[]) }   // buttons and fields: always English (pet.js UI)

impl Pet {
    pub fn setup_on(&self) -> bool { self.setup.is_some() }

    /// setup.js startSetup. desk: icons on your desktop; user: your Windows user name.
    pub fn start_setup(&mut self, rig: &mut Rig, rip: &std::path::Path, desk: Option<usize>, user: &str, profile: Option<&serde_json::Value>) {
        if self.setup.is_some() || self.tucked { return; }
        self.end_activity(rig);
        if self.walk.is_some() { self.walk = None; self.walk_step = 0; }
        self.talk.stop();
        // the show_* opening is authored for casual clothes (pajama sleeves detach in those gestures)
        let outfit = self.change_to.take().unwrap_or(rig.outfit);
        rig.ctl.animation_state.clear_tracks();
        rig.apply_outfit(&CASUAL);
        self.busy = true;
        self.then = None;
        let op = Opening::load(rip);
        let mut steps: VecDeque<Step> = [Step::Cue("intro_1"), Step::Cue("intro_2")].into();
        if self.langs.len() >= 2 { steps.push_front(Step::AskLang); }   // setup.js: language first, the performance plays in it
        if let Some(n) = desk { steps.push_back(Step::Cue(desk_key(n))); }
        if !user.is_empty() { steps.push_back(Step::Cue("name_ask_sys")); }
        steps.push_back(Step::Cue("name_ask"));
        steps.extend([Step::AskName, Step::AskAge, Step::AskGender, Step::Cue("name_flirt"), Step::Cue("post_1"), Step::Cue("post_2"), Step::Cue("post_3"),
            Step::AskBirthday, Step::Questions, Step::Save, Step::Cue("ending"), Step::End]);
        let draft = profile.and_then(|p| p.as_object().cloned()).unwrap_or_default();
        let questions = (0..QUESTIONS.len()).filter(|&i| op.text(QUESTIONS[i].0, "en").is_some()).collect();
        self.setup = Some(Box::new(SetupRun { op, steps, cue: None, asked: None, draft, questions, first_q: true, user: user.to_owned(), outfit, rerun: profile.is_some() }));
    }

    /// setup.js deskChanged: 15 s after a normal start, a comment when your desktop changed a lot since last time.
    pub fn desk_changed(&mut self, rip: &std::path::Path, count: usize) {
        let was = self.talk.mem.str("desk").parse::<usize>().ok();
        self.talk.mem.set_str("desk", count.to_string());
        let Some(was) = was else { return };
        if self.busy || self.setup.is_some() || self.tucked || self.talk.chain_on() { return; }
        let d = count.abs_diff(was);
        let key = if d >= was.max(15) { "desk_changed_major" } else if d >= 5 { "desk_changed" } else { return };   // shortcut: thresholds guessed (as 1.0.3)
        if let Some(t) = Opening::load(rip).text(key, &self.talk.lang) { let ms = (t.chars().count() as f64 * 80.0).max(3500.0); self.talk.show(&t, ms); }
    }

    /// Esc on a re-run (a profile exists): back to normal, nothing saved.
    pub fn cancel_setup(&mut self, rig: &mut Rig) {
        if !self.setup.as_ref().is_some_and(|r| r.rerun) { return; }   // the first run runs to its end
        self.card = None;
        self.card_close = true;
        self.finish_setup(rig);
    }

    fn finish_setup(&mut self, rig: &mut Rig) {
        let Some(run) = self.setup.take() else { return };
        self.talk.dismiss();
        rig.ctl.animation_state.clear_tracks();
        rig.apply_outfit(run.outfit);
        self.idle(rig);
    }

    fn start_cue(&mut self, rig: &mut Rig, key: &str) -> bool {
        let run = self.setup.as_mut().unwrap();
        let Some(mut text) = run.op.text(key, &self.talk.lang).or_else(|| match key { "name_ask" => Some(i18n::t(&self.talk.lang, "askName", &[])), _ => None }) else { return false };
        text = text.replace("{system_user}", &run.user);
        let line = OP_LINE.iter().find(|(k, _)| *k == key).map(|x| x.1).filter(|id| self.talk.has_voice(*id));
        // the opening's own take when it is in her voice language (setup.js cueOf: hello takes by speech language)
        let takes: &[u32] = if self.talk.voice == "cn" { &[1, 2, 3, 4, 5, 7, 10, 12] } else if self.talk.voice == "jp" { &[6, 8, 9, 11, 13, 14] } else { &[] };
        let clip = run.op.get(key, "soundId").filter(|s| s.strip_prefix("LillthSayHello_").and_then(|n| n.parse::<u32>().ok()).is_some_and(|n| takes.contains(&n)));
        let anim = run.op.get(key, "animation").filter(|a| rig.has(a));
        let min = (text.chars().count() as f64 * 0.075).max(2.2);
        let entry = anim.as_deref().and_then(|a| { rig.ctl.animation_state.set_empty_animation(T_FACE, 0.2); rig.play(a, false) });
        rig.cues.borrow_mut().clear();
        run.cue = Some(CueRun { entry, said: false, text, line, clip, t0: self.t, min, over: entry.is_none() });
        if anim.as_deref().is_none_or(|a| !rig.has_cue_events(a)) { self.cue_say(); }   // no cue events (hide, flirt): now
        true
    }

    fn cue_say(&mut self) {
        let Some(c) = self.setup.as_mut().and_then(|r| r.cue.as_mut()) else { return };
        if c.said { return; }
        c.said = true;
        let (line, clip, text) = (c.line, c.clip.clone(), c.text.clone());
        if !line.is_some_and(|id| self.talk.say_id_sticky(id)) {
            self.talk.show(&text, 0.0);
            if let Some(k) = clip { self.talk.speak_clip(&k); }
        }
    }

    fn ask(&mut self, rig: &mut Rig, step: Step, card: Card, error: String) {
        if rig.has("show_03_idle") { let _ = rig.ctl.animation_state.set_animation_by_name(T_BODY, "show_03_idle", true); }   // she waits for you
        self.setup.as_mut().unwrap().asked = Some(step);
        self.card = Some(CardReq { card, error, ok: ui("ok"), skip: ui("skip") });
    }

    fn ask_step(&mut self, rig: &mut Rig, step: Step, error: String) {
        let run = self.setup.as_ref().unwrap();
        let s = |k: &str| run.draft.get(k).map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_owned)).filter(|v| v != "null").unwrap_or_default();
        let card = match step {
            Step::AskName => Card::Text { number: false, placeholder: ui("namePh"), value: s("name"), skip: false },
            Step::ConfirmName => Card::Buttons(vec![(run.op.text("opt_confirm", "en").unwrap_or_else(|| ui("ok")), "yes".into()), (run.op.text("opt_reenter", "en").unwrap_or_else(|| ui("skip")), "again".into())]),
            Step::AskAge => Card::Text { number: true, placeholder: ui("agePh"), value: s("age"), skip: true },
            Step::AskGender => Card::Buttons(GENDERS.iter().map(|g| (ui(&format!("g.{g}")), (*g).to_owned())).collect()),
            Step::AskBirthday => {
                let b = s("birthday");
                let (m, d) = b.split_once('-').map_or((1, 1), |(m, d)| (m.parse().unwrap_or(1), d.parse().unwrap_or(1)));
                Card::Birthday { month: m, day: d }
            }
            Step::AskLang => {   // the current one first: Enter keeps it
                let cur = self.talk.lang.clone();
                let mut b: Vec<(String, String)> = self.langs.iter().map(|(t, l)| (l.clone(), t.clone())).collect();
                b.sort_by_key(|x| x.1 != cur);
                Card::Buttons(b)
            }
            Step::AskQuestion => Card::Buttons(run.questions.iter().map(|&i| (run.op.text(QUESTIONS[i].0, "en").unwrap_or_default(), i.to_string())).collect()),
            _ => return,
        };
        self.ask(rig, step, card, error);
    }

    /// The card's answer (Input::Card): "skip", or the value / button answer.
    pub fn card_answer(&mut self, rig: &mut Rig, a: &str) {
        let Some(step) = self.setup.as_mut().and_then(|r| r.asked.take()) else { return };
        self.card = None;
        self.card_close = true;
        let run = self.setup.as_mut().unwrap();
        match step {
            Step::AskName => {
                let n: String = a.chars().filter(|c| !matches!(*c as u32, 0..=0x1f | 0x7f) && !"{}<>".contains(*c)).collect();
                let n = n.trim().to_owned();
                let err = if n.is_empty() { ui("errName") } else if lilith_core::profile::name_width(&n) > 16 { ui("errLong") } else { String::new() };
                if !err.is_empty() { return self.ask_step(rig, step, err); }
                run.draft.insert("name".into(), n.into());
                run.steps.push_front(Step::ConfirmName);
                run.steps.push_front(Step::Cue("name_confirm"));   // "Shall Lilith call you that from now on?"
            }
            Step::ConfirmName => if a != "yes" { run.steps.push_front(Step::AskName); run.steps.push_front(Step::Cue("name_reenter")); },
            Step::AskAge => {
                if a == "skip" { run.draft.insert("age".into(), serde_json::Value::Null); }
                else {
                    match a.trim().parse::<u32>() {
                        Ok(n) if (1..=120).contains(&n) => { run.draft.insert("age".into(), n.into()); }
                        _ => return self.ask_step(rig, step, ui("errAge")),
                    }
                }
            }
            Step::AskLang => { if self.langs.iter().any(|l| l.0 == a) && a != self.talk.lang { self.lang_out = Some(a.to_owned()); } }
            Step::AskGender => { run.draft.insert("gender".into(), (if GENDERS.contains(&a) { a } else { "unsaid" }).into()); }
            Step::AskBirthday => { run.draft.insert("birthday".into(), if a == "skip" { serde_json::Value::Null } else { a.into() }); }
            Step::AskQuestion => {
                run.steps.push_front(Step::Questions);
                let i: usize = a.parse().unwrap_or(usize::MAX);
                if let Some(k) = run.questions.iter().position(|&q| q == i) {
                    run.questions.remove(k);
                    for c in QUESTIONS[i].1.iter().rev() { run.steps.push_front(Step::Cue(c)); }
                }
            }
            _ => {}
        }
        self.talk.dismiss();
    }

    /// One step of the performance per frame: cues run to their end, questions wait for the card.
    pub(super) fn setup_tick(&mut self, rig: &mut Rig) {
        let events: Vec<String> = std::mem::take(&mut *rig.cues.borrow_mut());
        if events.iter().any(|e| e == "show_text" || e == "show_voice") { self.cue_say(); }
        if let Some(c) = self.setup.as_mut().and_then(|r| r.cue.as_mut()) {
            if !c.over {
                c.over = match (c.entry, rig.current(T_BODY)) { (Some(e), Some((cur, _))) if cur == e => rig.finished(e), _ => true };
            }
            if !c.over { return; }
            self.cue_say();
            let c = self.setup.as_ref().unwrap().cue.as_ref().unwrap();
            if self.t - c.t0 < c.min { return; }
            self.setup.as_mut().unwrap().cue = None;
        }
        let run = self.setup.as_mut().unwrap();
        if run.asked.is_some() { return; }
        let Some(step) = run.steps.pop_front() else { return self.finish_setup(rig) };
        match step {
            Step::Cue("name_flirt") => {
                let adult = run.draft.get("age").and_then(|a| a.as_u64()).is_none_or(|a| a >= 18);
                let name = run.draft.get("name").and_then(|n| n.as_str()).unwrap_or("").to_lowercase();
                if adult && !run.user.is_empty() && name != run.user.to_lowercase() { self.start_cue(rig, "name_flirt"); }   // "a nickname only Lilith gets to use?"
            }
            Step::Cue(k) => { self.start_cue(rig, k); }
            Step::AskAge => {
                let name = run.draft.get("name").and_then(|n| n.as_str()).unwrap_or("").to_owned();
                self.talk.show(&i18n::t(&self.talk.lang, "askAge", &[("name", &name)]), 0.0);
                self.ask_step(rig, step, String::new());
            }
            Step::AskGender => { self.talk.show(&i18n::t(&self.talk.lang, "askGender", &[]), 0.0); self.ask_step(rig, step, String::new()); }
            Step::AskLang => { self.talk.show("Language? / 语言？ / 言語？", 0.0); self.ask_step(rig, step, String::new()); }
            Step::Questions => {   // "Is there anything you'd like to know about Lilith?" until all three are asked
                if run.questions.is_empty() { return; }
                let first = std::mem::replace(&mut run.first_q, false);
                run.steps.push_front(Step::AskQuestion);
                self.start_cue(rig, if first { "q_prompt_first" } else { "q_prompt_more" });
            }
            Step::Save => {
                // saved before her last line: closing now keeps it
                let p = serde_json::Value::Object(run.draft.clone());
                if let Some(c) = lilith_core::profile::clean(&p) {
                    self.talk.name = Some(c.name.clone());
                    self.adult = c.age.is_none_or(|a| a >= 18);
                    self.talk.adult = self.adult;
                }
                self.profile_out = Some(p);
            }
            Step::End => self.finish_setup(rig),
            s => self.ask_step(rig, s, String::new()),
        }
    }
}
