//! Replays every recorded session in tests/fixtures/*.jsonl (no network, no cost).
//! Each recorded line must parse to something other than Unknown, except the types listed below,
//! and a session must end in exactly one Result.
use lilith_cc::{parse_line, Event};

const IGNORED_TYPES: &[&str] = &["rate_limit_event", "system"];   // non-init system lines (hooks, status)

#[test]
fn replay_recorded_fixtures() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut n = 0;
    for f in std::fs::read_dir(&dir).unwrap().flatten().filter(|f| f.path().extension().is_some_and(|e| e == "jsonl")) {
        n += 1;
        let text = std::fs::read_to_string(f.path()).unwrap();
        let mut results = 0;
        for (i, line) in text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty()) {
            for e in parse_line(line) {
                match &e {
                    Event::Result { .. } => results += 1,
                    Event::Unknown(v) => {
                        let t = v["type"].as_str().unwrap_or("");
                        assert!(IGNORED_TYPES.contains(&t), "{}:{}: unhandled line type {t:?}", f.path().display(), i + 1);
                    }
                    _ => {}
                }
            }
        }
        assert_eq!(results, 1, "{}: one Result per session", f.path().display());
    }
    if n == 0 { eprintln!("no recorded fixtures yet: run scripts/record-cc-fixtures.ps1 on the Windows machine"); }
}
