//! firstrun.js (pure parts): find the player's game copy in any Steam library; check the extracted rip.
//! Running the Python extractor stays in the app (spawned once, on first run only).
use regex::Regex;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

pub const GAME_DIR: &str = "The NOexistenceN of Lilith";
pub const RIP_NEEDS: [&str; 5] = ["spine/Lilith.skel", "spine/Lilith.atlas", "spine/Lilith.png", "spine/Lilith_31.png", "dialogue/corpus.jsonl"];

/// The game's Unity data folder under an install: Lilith_Data on Windows/Proton, Lilith.app/Contents/Resources/Data
/// in the native macOS build (Steam installs that one on a Mac). Also takes the .app or the data folder itself.
pub fn game_data(dir: &Path) -> Option<PathBuf> {
    [dir.join("Lilith_Data"), dir.join("Lilith.app").join("Contents").join("Resources").join("Data"),
     dir.join("Contents").join("Resources").join("Data"), dir.to_path_buf()]
        .into_iter().find(|d| d.join("resources.assets").is_file())
}

pub fn is_game(dir: &Path) -> bool { game_data(dir).is_some() }

/// Steam's libraryfolders.vdf: every library ("path" "D:\\SteamLibrary").
pub fn library_paths(vdf: &str) -> Vec<String> {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""path"\s+"([^"]+)""#).unwrap());
    RE.captures_iter(vdf).map(|c| c[1].replace("\\\\", "\\")).collect()
}

/// Steam install roots from the registry (reg.exe, one-shot) plus the default folders.
pub fn steam_roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = vec![];
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)(?:SteamPath|InstallPath)\s+REG_SZ\s+(.+)").unwrap());
        for key in [r"HKCU\Software\Valve\Steam", r"HKLM\SOFTWARE\WOW6432Node\Valve\Steam"] {
            let out = std::process::Command::new("reg").args(["query", key]).creation_flags(0x0800_0000).output();   // CREATE_NO_WINDOW
            if let Ok(o) = out {
                if let Some(c) = RE.captures(&String::from_utf8_lossy(&o.stdout)) { roots.push(c[1].trim().replace('/', "\\").into()); }
            }
        }
        roots.push(r"C:\Program Files (x86)\Steam".into());
        roots.push(r"C:\Program Files\Steam".into());
    }
    #[cfg(not(windows))]
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        roots.push(home.join(".steam/steam"));
        roots.push(home.join(".local/share/Steam"));
    }
    let mut seen = std::collections::HashSet::new();
    roots.retain(|r| seen.insert(r.clone()));
    roots
}

/// LILITH_GAME, a folder picked before, then every Steam library.
pub fn find_game(env_game: Option<&Path>, picked: Option<&Path>, roots: &[PathBuf]) -> Option<PathBuf> {
    let mut tries: Vec<PathBuf> = env_game.into_iter().chain(picked).map(Path::to_path_buf).collect();
    for r in roots {
        tries.push(r.join("steamapps").join("common").join(GAME_DIR));
        if let Ok(vdf) = std::fs::read_to_string(r.join("steamapps").join("libraryfolders.vdf")) {
            tries.extend(library_paths(&vdf).into_iter().map(|l| PathBuf::from(l).join("steamapps").join("common").join(GAME_DIR)));
        }
    }
    tries.into_iter().find(|p| is_game(p))
}

pub fn rip_missing(rip: &Path) -> Vec<&'static str> {
    RIP_NEEDS.into_iter().filter(|f| !rip.join(f).exists()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn self_check_from_firstrun_js() {
        let tmp = crate::temp_dir("steam");
        let steam = tmp.join("Steam");
        let lib = tmp.join("D").join("SteamLibrary");
        std::fs::create_dir_all(steam.join("steamapps")).unwrap();
        let data = lib.join("steamapps").join("common").join(GAME_DIR).join("Lilith_Data");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(data.join("resources.assets"), "").unwrap();
        let esc = |p: &Path| p.display().to_string().replace('\\', "\\\\");
        std::fs::write(steam.join("steamapps").join("libraryfolders.vdf"),
            format!("\"libraryfolders\"\n{{\n\t\"0\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n\t\"1\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t\t\"apps\" {{ \"123\" \"1\" }}\n\t}}\n}}\n", esc(&steam), esc(&lib))).unwrap();
        let game = data.parent().unwrap();
        assert_eq!(library_paths("\"path\"\t\t\"D:\\\\SteamLibrary\""), ["D:\\SteamLibrary"]);
        assert_eq!(find_game(None, None, std::slice::from_ref(&steam)).as_deref(), Some(game), "found in a second Steam library");
        assert_eq!(find_game(None, None, &[tmp.join("nope")]), None);
        assert_eq!(find_game(Some(game), None, &[]).as_deref(), Some(game));
        assert_eq!(find_game(None, Some(game), &[]).as_deref(), Some(game));
        assert_eq!(rip_missing(&tmp), RIP_NEEDS);
        let mac_steam = tmp.join("mac").join("Steam");
        let mac = mac_steam.join("steamapps").join("common").join(GAME_DIR);
        let mac_data = mac.join("Lilith.app").join("Contents").join("Resources").join("Data");
        std::fs::create_dir_all(&mac_data).unwrap();
        std::fs::write(mac_data.join("resources.assets"), "").unwrap();
        assert_eq!(find_game(None, None, std::slice::from_ref(&mac_steam)).as_deref(), Some(mac.as_path()), "macOS Steam layout");
        assert_eq!(game_data(&mac).as_deref(), Some(mac.join("Lilith.app/Contents/Resources/Data").as_path()));
        assert!(is_game(&mac.join("Lilith.app")) && is_game(&mac.join("Lilith.app/Contents/Resources/Data")));
        std::fs::remove_dir_all(tmp).unwrap();
    }
}
