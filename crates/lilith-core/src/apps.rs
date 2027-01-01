//! apps.js: what kind of app is in front (process name without .exe + window title).
//! Only the kind/name ever leaves the core; titles are never stored or logged.
use regex::Regex;
use std::sync::LazyLock;

macro_rules! re {
    ($s:expr) => {
        LazyLock::new(|| Regex::new($s).unwrap())
    };
}

static KINDS: LazyLock<[(&str, Regex); 4]> = LazyLock::new(|| [
    ("video", Regex::new(r"(?i)^(vlc|mpc-hc(64)?|mpc-be(64)?|potplayer(mini)?(64)?|mpv|wmplayer|video\.ui|microsoft\.media\.player|plex)$").unwrap()),
    ("coding", Regex::new(r"(?i)^(code|code - insiders|cursor|windsurf|zed|devenv|idea64|pycharm64|webstorm64|clion64|rider64|goland64|phpstorm64|rustrover64|studio64|sublime_text|notepad\+\+|windowsterminal|wt|powershell|pwsh|cmd|wezterm-gui|alacritty|nvim-qt|neovide|godot.*|unity)$").unwrap()),
    ("design", Regex::new(r"(?i)^(photoshop|illustrator|krita|clipstudiopaint|sai2?|mspaint|gimp.*|inkscape|aseprite|paintdotnet|figma|medibangpaintpro)$").unwrap()),
    ("chat", Regex::new(r"(?i)^(discord|telegram|wechat|weixin|qq|slack|teams|ms-teams|whatsapp|signal|line|kakaotalk|element)$").unwrap()),
]);
static BROWSER: LazyLock<Regex> = re!(r"(?i)^(chrome|msedge|firefox|brave|opera|opera_gx|vivaldi|arc|zen|librewolf|waterfox|floorp)$");
static VIDEO_SITE: LazyLock<Regex> = re!(r"(?i)youtube|netflix|bilibili|哔哩哔哩|twitch|prime video|disney\+|crunchyroll|hulu|niconico|ニコニコ");
static CHAT_SITE: LazyLock<Regex> = re!(r"(?i)discord|whatsapp|telegram|messenger|slack");
static FIGMA: LazyLock<Regex> = re!(r"(?i)figma");
static PRIVATE_EXE: LazyLock<Regex> = re!(r"(?i)^(1password|bitwarden|keepass(xc)?|dashlane|enpass|lastpass|nordpass|proton pass|credentialuibroker|consent)$");
static PRIVATE_TITLE: LazyLock<Regex> = re!(r"(?i)inprivate|incognito|private browsing|password|passwort|密码|パスワード|sign[ -]?in|log[ -]?in\b|登录|ログイン|checkout|payment");

pub fn app_kind(exe: &str, title: &str) -> Option<&'static str> {
    if BROWSER.is_match(exe) {
        return Some(if VIDEO_SITE.is_match(title) { "video" } else if CHAT_SITE.is_match(title) { "chat" } else if FIGMA.is_match(title) { "design" } else { "browsing" });
    }
    KINDS.iter().find(|(_, re)| re.is_match(exe)).map(|(k, _)| *k)
}

/// Windows she shouldn't look at: password managers, private browsing, sign-in / payment pages.
pub fn is_private(exe: &str, title: &str) -> bool {
    PRIVATE_EXE.is_match(exe) || PRIVATE_TITLE.is_match(title)
}

const NAMES: &[(&str, &str)] = &[
    ("code", "VS Code"), ("code - insiders", "VS Code"), ("devenv", "Visual Studio"), ("windowsterminal", "the terminal"), ("wt", "the terminal"),
    ("powershell", "the terminal"), ("pwsh", "the terminal"), ("cmd", "the terminal"), ("idea64", "IntelliJ"), ("pycharm64", "PyCharm"),
    ("sublime_text", "Sublime Text"), ("notepad++", "Notepad++"), ("acad", "AutoCAD"), ("excel", "Excel"), ("winword", "Word"),
    ("powerpnt", "PowerPoint"), ("outlook", "Outlook"), ("msedge", "Edge"), ("chrome", "Chrome"), ("firefox", "Firefox"), ("brave", "Brave"),
    ("discord", "Discord"), ("telegram", "Telegram"), ("slack", "Slack"), ("teams", "Teams"), ("ms-teams", "Teams"), ("spotify", "Spotify"),
    ("steam", "Steam"), ("obsidian", "Obsidian"), ("claude", "Claude"), ("chatgpt", "ChatGPT"), ("kicad", "KiCad"),
];
static SITES: LazyLock<Vec<(Regex, &str)>> = LazyLock::new(|| {
    [(r"(?i)youtube", "YouTube"), (r"(?i)netflix", "Netflix"), (r"(?i)twitch", "Twitch"), (r"(?i)bilibili|哔哩哔哩", "Bilibili"), (r"(?i)github", "GitHub"),
     (r"(?i)reddit", "Reddit"), (r"(?i)chatgpt", "ChatGPT"), (r"(?i)claude", "Claude"), (r"(?i)gmail|outlook", "your mail"), (r"(?i)discord", "Discord")]
        .into_iter().map(|(r, n)| (Regex::new(r).unwrap(), n)).collect()
});

/// A name she can say for the app in front. Browsers: the site for the few she knows, else the browser.
pub fn app_name(exe: &str, title: &str) -> Option<String> {
    if exe.is_empty() {
        return None;
    }
    if BROWSER.is_match(exe) {
        if let Some((_, n)) = SITES.iter().find(|(re, _)| re.is_match(title)) {
            return Some((*n).into());
        }
    }
    let lower = exe.to_lowercase();
    if let Some((_, n)) = NAMES.iter().find(|(k, _)| *k == lower) {
        return Some((*n).into());
    }
    (crate::utf16_len(exe) <= 24).then(|| exe.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn self_check_from_apps_js() {
        assert_eq!(app_kind("Code", "pet.js - lilith-pet"), Some("coding"));
        assert_eq!(app_kind("chrome", "Lofi girl - YouTube - Google Chrome"), Some("video"));
        assert_eq!(app_kind("msedge", "Inbox - Outlook"), Some("browsing"));
        assert_eq!(app_kind("firefox", "#general | Discord"), Some("chat"));
        assert_eq!(app_kind("CLIPStudioPaint", ""), Some("design"));
        assert_eq!(app_kind("Discord", ""), Some("chat"));
        assert_eq!(app_kind("vlc", "movie.mkv"), Some("video"));
        assert_eq!(app_kind("explorer", "Downloads"), None);
        assert_eq!(app_kind("lilith-pet", ""), None);
        assert!(is_private("msedge", "New InPrivate tab - Microsoft Edge") && is_private("chrome", "Sign in - Google Accounts - Google Chrome") && is_private("1Password", ""));
        assert!(!is_private("chrome", "YouTube - Google Chrome"));
        assert_eq!(
            [app_name("Code", "x"), app_name("brave", "Lofi - YouTube - Brave"), app_name("brave", "Inbox"), app_name("", "")],
            [Some("VS Code".into()), Some("YouTube".into()), Some("Brave".into()), None]
        );
    }
}
