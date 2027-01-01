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
            No Steam library here has it. Show me the game folder?\n\n\
            You can also copy the LilithRip folder from a Windows PC that runs Lilith to {}.", super::rip_dir().display());
        match super::os::ask(TITLE, &text) {
            Some(true) => {}
            Some(false) => return None,
            None => { super::os::message(TITLE, &text, false); return None; }
        }
        let dir = super::os::pick_folder("The NOexistenceN of Lilith folder")?;
        if firstrun::is_game(&dir) { crate::menu::set_value("gameDir", dir.to_string_lossy().into_owned().into()); return Some(dir); }
        super::os::message("Please choose the installed game folder", &format!("This folder does not contain the game (Lilith_Data, or Lilith.app on a Mac):\n{}", dir.display()), true);
    }
}

fn python() -> Option<String> {
    std::env::var("LILITH_PYTHON").ok().into_iter().chain(["python3".to_owned(), "python".to_owned()])
        .find(|p| Command::new(p).arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success()))
}

/// A banner that doesn't wait for anyone (macOS Notification Center, notify-send on Linux).
fn notify(title: &str, text: &str) {
    let q = |s: &str| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""));
    let cmd = if cfg!(target_os = "macos") { Command::new("osascript").args(["-e", &format!("display notification {} with title {}", q(text), q(title))]).spawn() }
        else { Command::new("notify-send").args([title, text]).spawn() };
    if let Ok(mut c) = cmd { std::thread::spawn(move || c.wait()); }
}

/// A Python with UnityPy: the system one if it already has it, else a venv of our own in the data folder
/// (pip --user is refused by Homebrew / distro Pythons, PEP 668), else pip --user as the last resort.
fn unity_python(py: &str, run: &mut dyn FnMut(&str, &[String]) -> bool) -> Option<String> {
    let has = |p: &str| Command::new(p).args(["-c", "import UnityPy"]).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
    if has(py) { return Some(py.to_owned()); }
    let venv = super::data_dir().join("python");
    let vpy = venv.join("bin").join("python3").to_string_lossy().into_owned();
    if !Path::new(&vpy).is_file() { run(py, &["-m".into(), "venv".into(), venv.to_string_lossy().into_owned()]); }
    if Path::new(&vpy).is_file() && (has(&vpy) || run(&vpy, &["-m".into(), "pip".into(), "install".into(), "--disable-pip-version-check".into(), "UnityPy==1.25.4".into()])) && has(&vpy) { return Some(vpy); }
    (run(py, &["-m".into(), "pip".into(), "install".into(), "--user".into(), "UnityPy==1.25.4".into()]) && has(py)).then(|| py.to_owned())
}

/// The bundled extractor (PyInstaller, scripts/build-extractor.py): release builds need no Python at all.
fn bundled_extractor() -> Option<PathBuf> {
    let here = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)).unwrap_or_default();
    [here.join("../Resources/extractor/lilith-extractor"), here.join("../share/lilith-desktop/extractor/lilith-extractor"), here.join("extractor/lilith-extractor")]
        .into_iter().find(|p| p.is_file())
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
    let bundled = bundled_extractor();
    let py = python();
    if bundled.is_none() && py.is_none() {
        super::os::message("One-time setup needs Python 3", "Lilith reads her model, voices and lines from your game with a small Python script, once.\n\nInstall Python 3 (your package manager, or python.org on macOS), then start Lilith again.", true);
        return false;
    }
    let script = script();
    if bundled.is_none() && script.is_none() { super::fatal("The asset preparation script (extract_lilith.py) is missing from this install. Reinstall Lilith."); return false; }
    super::log(&format!("preparing {} from {} ({})", rip.display(), game.display(), if bundled.is_some() { "bundled extractor" } else { "python" }));
    notify("Lilith is getting ready", "Reading her model, voices and lines from your game. Only this once: about a minute or two, then she appears.");
    // progress: zenity's pulsing bar on Linux when it's there (the extractor's lines as its text), else just the log
    let mut bar = Command::new("zenity").args(["--progress", "--pulsate", "--no-cancel", "--auto-close", "--title", "Lilith - preparing", "--text", "Preparing Lilith from your game files... This takes a few minutes, only once."])
        .stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok();
    let mut last: Vec<String> = vec![];
    let mut run = |prog: &str, args: &[String]| -> bool {
        use std::io::{BufRead, Write};
        let Ok(mut c) = Command::new(prog).args(args).env("PYTHONUNBUFFERED", "1").env("PYTHONUTF8", "1").stdout(Stdio::piped()).stderr(Stdio::piped()).spawn() else { return false };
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
    let extra: Vec<String> = std::env::var("LILITH_EXTRACT_ARGS").unwrap_or_default().split(' ').filter(|s| !s.is_empty()).map(str::to_owned).collect();
    let paths = [game.to_string_lossy().into_owned(), rip.to_string_lossy().into_owned()];
    let why = if let Some(x) = &bundled {
        if !run(&x.to_string_lossy(), &[&paths[..], &extra].concat()) { Some("the extractor failed") } else { None }
    } else {
        let (py, script) = (py.unwrap_or_default(), script.unwrap_or_default());
        match unity_python(&py, &mut run) {
            None => Some("installing UnityPy failed (pip; or set LILITH_PYTHON to a Python that has UnityPy 1.25.4)"),
            Some(upy) => (!run(&upy, &[&["-u".into(), "-I".into(), script.to_string_lossy().into_owned()][..], &paths, &extra].concat())).then_some("the script failed"),
        }
    };
    let why = why.or_else(|| (!firstrun::rip_missing(rip).is_empty()).then_some("files are missing afterwards"));
    if let Some(mut b) = bar.take() { drop(b.stdin.take()); let _ = b.wait(); }
    let Some(what) = why else { return true };
    super::fatal(&format!("Lilith couldn't be prepared from the game ({what}).\n\n{}\n\nThe log is in {}.", last[last.len().saturating_sub(8)..].join("\n"), super::data_dir().join("lilith.log").display()));
    false
}
