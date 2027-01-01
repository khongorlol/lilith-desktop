//! First run on Linux / macOS (setup.rs's counterpart): find the player's game (a Steam library, Proton included,
//! or a folder you pick), then read her files from it once into ~/LilithRip with extract_lilith.py and Python 3.
//! A LilithRip folder copied over from a Windows PC works as it is.
use lilith_core::firstrun;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const TITLE: &str = "Lilith needs The NOexistenceN of Lilith";

fn locate_game() -> Option<PathBuf> {
    let picked = crate::menu::get().get("gameDir").and_then(|v| v.as_str()).map(PathBuf::from);
    let env = std::env::var_os("LILITH_GAME").map(PathBuf::from);
    let mut roots = firstrun::steam_roots();
    roots.push(super::home().join("Library").join("Application Support").join("Steam"));   // macOS Steam
    loop {
        if let Some(g) = firstrun::find_game(env.as_deref(), picked.as_deref(), &roots) { return Some(g); }
        let text = format!("Lilith needs the animation, dialogue and audio from your own installed copy of The NOexistenceN of Lilith (Steam).\n\n\
            No Steam library here has it. Show me the game folder (the one with Lilith_Data in it)?\n\n\
            You can also copy the LilithRip folder from a Windows PC that runs Lilith to {}.", super::rip_dir().display());
        match super::os::ask(TITLE, &text) {
            Some(true) => {}
            Some(false) => return None,
            None => { super::os::message(TITLE, &text, false); return None; }
        }
        let dir = super::os::pick_folder("The NOexistenceN of Lilith folder (with Lilith_Data in it)")?;
        if firstrun::is_game(&dir) { crate::menu::set_value("gameDir", dir.to_string_lossy().into_owned().into()); return Some(dir); }
        super::os::message("Please choose the installed game folder", &format!("This folder does not contain Lilith_Data/resources.assets:\n{}", dir.display()), true);
    }
}

fn python() -> Option<String> {
    std::env::var("LILITH_PYTHON").ok().into_iter().chain(["python3".to_owned(), "python".to_owned()])
        .find(|p| Command::new(p).arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success()))
}

/// extract_lilith.py from the install (Linux: next to the exe or ../share/lilith; macOS: the app's Resources).
fn script() -> Option<PathBuf> {
    let here = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)).unwrap_or_default();
    [here.join("extract_lilith.py"), here.join("../share/lilith-desktop/extract_lilith.py"), here.join("../Resources/extract_lilith.py"), here.join("../../extract_lilith.py"), here.join("../../../extract_lilith.py")]
        .into_iter().find(|p| p.is_file())
}

/// main.js prepareRip: true once the rip has everything (it may already).
pub fn prepare_rip(rip: &Path) -> bool {
    if firstrun::rip_missing(rip).is_empty() { return true; }
    let Some(game) = locate_game() else { return false };
    let Some(py) = python() else {
        super::os::message("One-time setup needs Python 3", "Lilith reads her model, voices and lines from your game with a small Python script, once.\n\nInstall Python 3 (your package manager, or python.org on macOS), then start Lilith again.", true);
        return false;
    };
    let Some(script) = script() else { super::fatal("The asset preparation script (extract_lilith.py) is missing from this install. Reinstall Lilith."); return false };
    if super::os::ask("Prepare Lilith from your game files?", &format!("Reads her model, voices and lines from\n{}\ninto\n{}\n\nOnly once. It takes a few minutes and about 1-2 GB.", game.display(), rip.display())) == Some(false) { return false; }
    // progress: zenity's pulsing bar on Linux when it's there (the extractor's lines as its text), else just the log
    let mut bar = Command::new("zenity").args(["--progress", "--pulsate", "--no-cancel", "--auto-close", "--title", "Lilith - preparing", "--text", "Preparing Lilith from your game files... This takes a few minutes, only once."])
        .stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok();
    let mut last: Vec<String> = vec![];
    let mut run = |args: &[String]| -> bool {
        use std::io::{BufRead, Write};
        let Ok(mut c) = Command::new(&py).args(args).env("PYTHONUNBUFFERED", "1").env("PYTHONUTF8", "1").stdout(Stdio::piped()).stderr(Stdio::piped()).spawn() else { return false };
        let err = c.stderr.take().map(|e| std::thread::spawn(move || std::io::BufReader::new(e).lines().map_while(Result::ok).collect::<Vec<_>>()));
        if let Some(o) = c.stdout.take() {
            for l in std::io::BufReader::new(o).lines().map_while(Result::ok) {
                super::log(&format!("extract {l}"));
                if let Some(i) = bar.as_mut().and_then(|b| b.stdin.as_mut()) { let _ = writeln!(i, "# {}", l.chars().take(200).collect::<String>()); }
                last.push(l);
                if last.len() > 30 { last.remove(0); }
            }
        }
        for l in err.and_then(|t| t.join().ok()).unwrap_or_default() { super::log(&format!("extract {l}")); last.push(l); }
        c.wait().is_ok_and(|s| s.success())
    };
    let has = Command::new(&py).args(["-c", "import UnityPy"]).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
    let extra: Vec<String> = std::env::var("LILITH_EXTRACT_ARGS").unwrap_or_default().split(' ').filter(|s| !s.is_empty()).map(str::to_owned).collect();
    let why = if !has && !run(&["-m".into(), "pip".into(), "install".into(), "--user".into(), "UnityPy==1.25.4".into()]) { Some("installing UnityPy failed (pip; on some systems: pipx or a venv, then LILITH_PYTHON)") }
        else if !run(&[&["-u".into(), "-I".into(), script.to_string_lossy().into_owned(), game.to_string_lossy().into_owned(), rip.to_string_lossy().into_owned()][..], &extra].concat()) { Some("the script failed") }
        else if !firstrun::rip_missing(rip).is_empty() { Some("files are missing afterwards") } else { None };
    if let Some(mut b) = bar.take() { drop(b.stdin.take()); let _ = b.wait(); }
    let Some(what) = why else { return true };
    super::fatal(&format!("Lilith couldn't be prepared from the game ({what}).\n\n{}\n\nThe log is in {}.", last[last.len().saturating_sub(8)..].join("\n"), super::data_dir().join("lilith.log").display()));
    false
}
