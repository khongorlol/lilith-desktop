//! First run (main.js prepareRip + firstrun.js): find the player's game, read her files from it once into ~/LilithRip
//! with the bundled extractor (or extract_lilith.py), and take over 1.0.x settings on the first 2.0 start.
use lilith_core::firstrun;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{FileOpenDialog, IFileOpenDialog, ShellExecuteW, FOS_PICKFOLDERS, SIGDN_FILESYSPATH};
use windows::Win32::UI::WindowsAndMessaging::*;

const NO_WINDOW: u32 = 0x0800_0000;

/// 1.0.x userData (Electron app name "lilith-pet"): its settings.json and day.json are copied once, never moved, so
/// 1.0.x keeps working and nothing is lost if 2.0 is removed.
pub fn migrate(dir: &Path) {
    if dir.join("settings.json").exists() { return; }
    let Some(old) = std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("lilith-pet")) else { return };
    let _ = std::fs::create_dir_all(dir);
    for f in ["settings.json", "day.json"] {
        if old.join(f).is_file() {
            match std::fs::copy(old.join(f), dir.join(f)) {
                Ok(_) => crate::log_line(&format!("took over 1.0 {f}")),
                Err(e) => crate::log_line(&format!("1.0 {f} not copied: {e}")),
            }
        }
    }
}

fn ask(text: &str, title: &str, flags: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    unsafe { MessageBoxW(None, &HSTRING::from(text), &HSTRING::from(title), flags | MB_TOPMOST) }
}

pub fn pick_folder(title: &str) -> Option<PathBuf> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        d.SetOptions(d.GetOptions().ok()? | FOS_PICKFOLDERS).ok()?;
        let _ = d.SetTitle(&HSTRING::from(title));
        d.Show(None).ok()?;
        let p = d.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = p.to_string().ok();
        windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _));
        s.map(PathBuf::from)
    }
}

fn open(url: &str) { unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(url), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL); } }

/// Python for the extractor: LILITH_PYTHON, the py launcher, python, python3.
fn find_python() -> Option<Vec<String>> {
    use std::os::windows::process::CommandExt;
    let env = std::env::var("LILITH_PYTHON").ok().map(|p| vec![p]);
    env.into_iter().chain([vec!["py".into(), "-3".into()], vec!["python".into()], vec!["python3".into()]])
        .find(|c| Command::new(&c[0]).args(&c[1..]).arg("--version").creation_flags(NO_WINDOW).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success()))
}

/// The game's folder, asking the player when no Steam library has it. Saves a picked folder (gameDir).
fn locate_game() -> Option<PathBuf> {
    let picked = crate::menu::get().get("gameDir").and_then(|v| v.as_str()).map(PathBuf::from);
    let env = std::env::var_os("LILITH_GAME").map(PathBuf::from);
    loop {
        if let Some(g) = firstrun::find_game(env.as_deref(), picked.as_deref(), &firstrun::steam_roots()) { return Some(g); }
        let r = ask("Lilith needs the animation, dialogue and audio from your own installed copy of The NOexistenceN of Lilith (Steam).\n\n\
            Yes: show me where the game is.\nNo: find the game on Steam.\nCancel: quit.", "Lilith needs The NOexistenceN of Lilith", MB_YESNOCANCEL | MB_ICONINFORMATION);
        if r == IDNO {
            open("https://store.steampowered.com/search/?term=The%20NOexistenceN%20of%20Lilith");
            if ask("Once Steam finishes installing the game, click OK. Lilith will find it in your Steam libraries.", "Install the game, then continue", MB_OKCANCEL) != IDOK { return None; }
            continue;
        }
        if r != IDYES { return None; }
        let Some(dir) = pick_folder("The NOexistenceN of Lilith folder (with Lilith_Data in it)") else { continue };
        if firstrun::is_game(&dir) { crate::menu::set_value("gameDir", dir.to_string_lossy().into_owned().into()); return Some(dir); }
        ask(&format!("This folder does not contain Lilith_Data\\resources.assets:\n{}", dir.display()), "Please choose the installed game folder", MB_OK | MB_ICONWARNING);
    }
}

/// main.js prepareRip: true once the rip has everything (it may already).
pub fn prepare_rip(rip: &Path) -> bool {
    if firstrun::rip_missing(rip).is_empty() { return true; }
    let Some(game) = locate_game() else { return false };
    let here = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)).unwrap_or_default();
    let exe = [here.join("extractor").join("lilith-extractor.exe"), here.join("resources").join("extractor").join("lilith-extractor.exe")].into_iter().find(|p| p.is_file());
    let script = [here.join("extract").join("extract_lilith.py"), here.join("resources").join("extract").join("extract_lilith.py"), here.join("..").join("extract_lilith.py")].into_iter().find(|p| p.is_file());
    let py = if exe.is_some() { None } else { find_python() };
    if exe.is_none() && py.is_none() {
        if ask("Lilith reads her model, voices and lines from your game with a small Python script, once.\n\nInstall Python 3.12 from python.org (tick \"Add python.exe to PATH\"), then start Lilith again.\n\nOpen python.org now?",
            "One-time setup needs Python 3", MB_YESNO | MB_ICONINFORMATION) == IDYES { open("https://www.python.org/downloads/"); }
        return false;
    }
    if exe.is_none() && script.is_none() { crate::win::fatal("The asset preparation tool is missing from this install. Reinstall Lilith."); return false; }
    if ask(&format!("Reads her model, voices and lines from\n{}\ninto\n{}\n\nOnly once. It takes a few minutes and about 1-2 GB.", game.display(), rip.display()),
        "Prepare Lilith from your game files?", MB_OKCANCEL | MB_ICONQUESTION) != IDOK { return false; }

    let (tx, rx) = std::sync::mpsc::channel::<Result<String, Option<&'static str>>>();
    let (rip2, game2) = (rip.to_path_buf(), game.clone());
    std::thread::spawn(move || {
        let run = |cmd: &str, args: &[String]| -> bool {
            use std::io::BufRead;
            use std::os::windows::process::CommandExt;
            let child = Command::new(cmd).args(args).env("PYTHONUNBUFFERED", "1").env("PYTHONUTF8", "1").creation_flags(NO_WINDOW)
                .stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
            let mut child = match child { Ok(c) => c, Err(e) => { let _ = tx.send(Ok(e.to_string())); return false; } };
            let err = child.stderr.take().map(|e| { let tx = tx.clone(); std::thread::spawn(move || for l in std::io::BufReader::new(e).lines().map_while(Result::ok) { let _ = tx.send(Ok(l)); }) });
            if let Some(o) = child.stdout.take() { for l in std::io::BufReader::new(o).lines().map_while(Result::ok) { let _ = tx.send(Ok(l)); } }
            if let Some(t) = err { let _ = t.join(); }
            child.wait().is_ok_and(|s| s.success())
        };
        let extra: Vec<String> = std::env::var("LILITH_EXTRACT_ARGS").unwrap_or_default().split(' ').filter(|s| !s.is_empty()).map(str::to_owned).collect();
        let paths = [game2.to_string_lossy().into_owned(), rip2.to_string_lossy().into_owned()];
        let why = if let Some(exe) = exe {
            (!run(&exe.to_string_lossy(), &[&paths[..], &extra].concat())).then_some("extract")
        } else {
            let py = py.unwrap();
            let has = |py: &[String]| { use std::os::windows::process::CommandExt; Command::new(&py[0]).args(&py[1..]).args(["-c", "import UnityPy"]).creation_flags(NO_WINDOW).status().is_ok_and(|s| s.success()) };
            if !has(&py) && !run(&py[0], &[&py[1..], &["-m".into(), "pip".into(), "install".into(), "--user".into(), "UnityPy==1.25.4".into()]].concat()) { Some("pip") }
            else { (!run(&py[0], &[&py[1..], &["-u".into(), "-I".into(), script.unwrap().to_string_lossy().into_owned()], &paths[..], &extra].concat())).then_some("extract") }
        };
        let why = why.or_else(|| (!firstrun::rip_missing(&rip2).is_empty()).then_some("incomplete"));
        let _ = tx.send(Err(why));
    });

    // the progress window: the extractor's last line, until it ends
    let bar = progress_window();
    let mut last: Vec<String> = vec![];
    let why = loop {
        unsafe {
            let mut m = MSG::default();
            while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() { let _ = TranslateMessage(&m); DispatchMessageW(&m); }
        }
        match rx.recv_timeout(std::time::Duration::from_millis(50)) {
            Ok(Ok(line)) => {
                crate::log_line(&format!("extract {line}"));
                if let Some((_, text)) = bar { unsafe { let _ = SetWindowTextW(text, &HSTRING::from(line.chars().rev().take(300).collect::<Vec<_>>().into_iter().rev().collect::<String>())); } }
                last.push(line);
                if last.len() > 30 { last.remove(0); }
            }
            Ok(Err(why)) => break why,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(_) => break Some("extract"),
        }
    };
    if let Some((w, _)) = bar { unsafe { let _ = DestroyWindow(w); } }
    let Some(why) = why else { return true };
    let what = match why { "pip" => "installing UnityPy failed", "extract" => "the script failed", _ => "files are missing afterwards" };
    crate::win::fatal(&format!("Lilith couldn't be prepared from the game ({what}).\n\n{}\n\nThe log is in %LOCALAPPDATA%\\LilithRust\\lilith.log.", last[last.len().saturating_sub(8)..].join("\n")));
    false
}

unsafe extern "system" fn prep_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT { unsafe { DefWindowProcW(h, m, w, l) } }

fn progress_window() -> Option<(HWND, HWND)> {
    unsafe {
        let hinst = GetModuleHandleW(None).ok()?;
        let wc = WNDCLASSW { lpfnWndProc: Some(prep_proc), hInstance: hinst.into(), lpszClassName: w!("LilithPrep"),
            hbrBackground: windows::Win32::Graphics::Gdi::HBRUSH((windows::Win32::Graphics::Gdi::COLOR_WINDOW.0 + 1) as usize as _), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() };
        RegisterClassW(&wc);
        let (sw, sh) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        let w = CreateWindowExW(WS_EX_TOPMOST, w!("LilithPrep"), w!("Lilith - preparing"), WS_CAPTION | WS_VISIBLE, (sw - 520) / 2, (sh - 170) / 2, 520, 170, None, None, Some(hinst.into()), None).ok()?;
        let _ = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!("Preparing Lilith from your game files... This takes a few minutes, only once."), WS_CHILD | WS_VISIBLE, 16, 12, 480, 36, Some(w), None, Some(hinst.into()), None);
        let t = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!(""), WS_CHILD | WS_VISIBLE, 16, 56, 480, 60, Some(w), None, Some(hinst.into()), None).ok()?;
        Some((w, t))
    }
}
