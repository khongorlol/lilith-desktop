<p align="center">
  <img src="docs/images/lilith-hero.png" alt="Lilith — a little company, a little mischief" width="100%">
</p>

<h1 align="center">☾ Lilith Desktop ✦</h1>
<p align="center"><strong>A little company. A little mischief.</strong><br>A desktop pet, a coding companion, and someone to steal a little space on your screen.</p>

<p align="center">
  <img alt="Windows x64" src="https://img.shields.io/badge/Windows-x64-b9a8db?style=flat-square&labelColor=211d2d">
  <img alt="macOS and Linux untested" src="https://img.shields.io/badge/macOS_%26_Linux-untested-8a8296?style=flat-square&labelColor=211d2d">
  <img alt="Native Rust" src="https://img.shields.io/badge/Built_with-Rust-d8b6cb?style=flat-square&labelColor=211d2d">
  <img alt="Original game voice" src="https://img.shields.io/badge/Voice-original_game-d8b6cb?style=flat-square&labelColor=211d2d">
  <img alt="Optional local chat" src="https://img.shields.io/badge/Chat-local_Ollama-abc7d9?style=flat-square&labelColor=211d2d">
  <img alt="Unofficial fan project" src="https://img.shields.io/badge/Unofficial-fan_project-c8bedc?style=flat-square&labelColor=211d2d">
</p>

<p align="center"><a href="#why-shes-here">Our little introduction</a> · <a href="#see-her-on-your-desktop">Meet Lilith</a> · <a href="#install-or-run">Get started</a> · <a href="#controls">Controls</a> · <a href="#give-lilith-a-chat-model">Local chat</a></p>

> [!IMPORTANT]
> **Windows only for now.** The download and every test so far are Windows 10/11 x64. macOS and Linux support is in the source as an untested preview: it hasn't been run on a real Mac or Linux desktop yet, so expect problems there.

---

## Why she's here

**Me:** I'll be honest: I don't really like where the second game is going. The original theme and aesthetic were a big part of why I loved it, and I feel like some of that got stripped away.

But the desktop pet? I still love that part.

The creators had already given her the model, the animations, the voices, and all those little reactions. I wanted to take that pet and make her more interactive—to have her around while I'm coding, listening to music, or just spending too much time at my desk.

So I added Claude Code reactions, time awareness, music controls, and optional local chat. I'm trying to keep what made her feel like Lilith in the first place, especially her original voice and interactions.

> **Lilith:** “They say it's a project. I think they just wanted me to stay a little longer.”

I still want you to get the game and support its creators. This companion prepares its character assets from **your own installed copy**. Their character work is theirs; the added desktop behavior is my part.


## See her on your desktop

<p align="center">
  <img src="docs/images/lilith-in-action.gif" alt="Lilith greeting, waving, giggling, and casting magic using her actual animations" width="500"><br>
  <sub>✦ A familiar face. A little hello. Some room for mischief. ✦</sub>
</p>

<table>
<tr>
<td align="center" width="50%"><img src="docs/images/lilith-greeting.png" alt="Lilith in her casual outfit" width="350"><br><strong>Someone to come back to</strong><br>Original expressions, game recordings, and little reactions.</td>
<td align="center" width="50%"><img src="docs/images/lilith-chat.png" alt="Earlier preview of Lilith's chat and compact controls" width="350"><br><strong>Company while you work</strong><br>Coding shortcuts, conversation, and music within reach.</td>
</tr>
</table>

<sub>These are staged renderer captures using the real character animations. Captions are demo text. The still images show an earlier interface; the current source has a smaller toolbar and glass-style text bar. This gallery is an animation showcase, not proof of every integration below.</sub>

## What we do together

| | Me | Lilith |
|---|---|---|
| **✦ Coding company** | Claude Code hooks tell her when coding activity happens. | “I'll be here for the little victories.” |
| **♫ Music** | Previous, play/pause, and next controls in her compact right-click toolbar. | “You pick the song. I'll keep you company.” |
| **☾ A little space** | Tuck her away with sparkles and bring her back to her previous spot. | “Call me when you want me back.” |
| **♡ Everyday moments** | Head pats, game dialogue, morning greetings, outfits, and resting on your desktop. | “Not everything needs to be a big conversation.” |
| **✎ Optional chat** | Text conversations through a local Ollama model. | “You can tell me what's on your mind.” |

**Her voice comes from the game.** AI-generated speech is paused while I work on its quality. You don't need an LLM or a voice model just to enjoy the desktop pet.

## Make yourself at home

1. **Install your own copy of the original game.** Her first setup uses it to prepare the assets.
2. **Start Lilith and follow asset setup.** The prepared assets are reused afterward.
3. **Make room for her.** Drag her, right-click for the compact toolbar, or use the tray for the rest of her settings.
4. **Add local chat if you want it.** [Ollama and model instructions are below](#give-lilith-a-chat-model).

> **Lilith:** “We can start with just a hello.”

---

## Current status

**Version 2.0.0, Windows x64.** [Download Lilith 2 Setup](https://github.com/khongorlol/lilith-desktop/releases/latest). Executables are release attachments, not files in the source repository.

2.0 is a native rewrite (Rust, Direct3D 11) of the 1.0.3 Electron app with the same character, voice and behaviour. Measured idle on the same PC (Ryzen 7 7800X3D, Radeon RX 9070, 2 runs each):

| | 1.0.3 (Electron) | 2.0 (Rust) |
|---|---|---|
| Memory (private) | 735 MB in 7 processes | 115 MB in 1 process |
| Window on screen after launch | 1.1-1.5 s | 0.13 s |
| Install size | 430 MB | 47 MB |
| GPU memory | 232 MB | 66 MB |
| Drag lag behind the cursor | 15 px | 2 px |
| CPU (one core) | 9-15 % at 60 fps | about 6 % at 60 fps, more at 120-200 fps |

New in 2.0:

- **Scroll wheel over her:** her voice volume. **Ctrl + wheel:** her size, scaled smoothly on the GPU with her feet kept in place. Both show in a small pill above her head.
- **Claude Code Drive mode:** talk to Claude through her (`/cc ...` in her chat, or `Ctrl+Alt+K`). Claude's actions drive her animations, every permission is asked on a card, and she sums up each turn.
- **Frame rate:** tray, then Settings, then Frame rate: 60, 120, 144 or 200 fps (144 by default). 60 uses the least CPU.
- **Talk menu that stays out of her way:** compact topic chips, at most three rows above her head; scroll the wheel over the bubble for the rest.
- **Animation debugger:** tray, then Demo, then Animation debugger. Steps through every animation by name (Prev, Next, Replay, Auto-play), or jump to any one.
- One small install, no Node.js needed for Claude hooks, and 1.0.x settings are taken over on first start (1.0.x itself is left alone).

The Windows downloads are unsigned. See the [changelog](CHANGELOG.md) for what was checked.

### What changed: macOS and Linux (preview)

> [!WARNING]
> Untested. Lilith is Windows only for now. The macOS and Linux code builds from source, but nobody has run it on a real Mac or Linux desktop with the game yet.

Lilith can now be built from source on macOS and Linux. Windows is unchanged.

- **Same Lilith, new backends:** a native window that stays on top and lets clicks through where she isn't drawn, a GPU renderer (Metal on macOS, Vulkan or OpenGL on Linux) running the same Spine shader as Windows, and the same tray menu, hotkeys (`Ctrl+Alt+C`, `Ctrl+Alt+K`, `Ctrl+Alt+L`) and settings.
- **Her bar, volume / size pill, chat box and cards** draw inside her own window instead of separate windows.
- **Music:** Spotify and other players through MPRIS on Linux, Spotify or Music through AppleScript on macOS.
- **Voice:** game clips play through `afplay` on macOS and `pw-play`, `paplay` or `aplay` on Linux.
- **App awareness:** the foreground app, fullscreen tucking, idle time and title-bar perches use X11 on Linux and Quartz / AppKit on macOS.
- **Claude Code:** hooks and Drive mode work the same way. The Claude panel opens as a text file in your editor.
- **First run:** finds the game in Steam libraries (or asks for the folder) and runs the extractor with Python 3.
- **Packaging:** `scripts/package-linux.sh` makes a tarball with a `.desktop` entry, `scripts/package-macos.sh` makes a `Lilith.app` that lives in the menu bar.
- **Self-checks without the game:** `lilith-rs --headless-test out.png` renders a test frame on the GPU, and `lilith-rs --window-test` opens the real window for 8 seconds.

Preview means it has passed the automated tests, a GPU self-test and a window test on Linux, and compiles for macOS, but hasn't yet been tried on a real Mac or Linux desktop with the game. Linux needs an X11 session or XWayland (Wayland can't place windows). There are no prebuilt Mac or Linux downloads yet.

## Requirements

- Windows 10 or 11, x64, with a Direct3D 11 GPU.
- Your own installed copy of *The NOexistenceN of Lilith* for the one-time asset preparation. Lilith reads the model, voices and dialogue from it into `%USERPROFILE%\LilithRip` and reuses them afterwards. The setup includes the extraction tool, so no Python is needed.
- About 1-2 GB for the extracted game data.
- macOS and Linux (preview, built from source; see below): macOS 11+ (Metal), or Linux with an X11 session or XWayland and Vulkan or OpenGL drivers. Python 3 runs the one-time extraction there (it installs UnityPy with pip if missing) and the data goes to `~/LilithRip`. You can also copy `LilithRip` over from a Windows PC.
- Optional: Spotify desktop for music controls; Ollama with a chat model for conversation; Claude Code for coding reactions and Drive mode.

The model, textures, voices and dialogue are never bundled or downloaded by this project: they come from your copy of the game. The app icon is original art, not taken from the game.

## Install, update, or uninstall

| File | Use |
|---|---|
| `Lilith.2.Setup.<version>.exe` | Installs Lilith 2 for the current user, with Desktop and Start Menu shortcuts. |

- **Install:** run the setup. It installs to `%LOCALAPPDATA%\Programs\Lilith 2` and can run next to 1.0.x.
- **Update:** tray, then **Check for updates**. It finds the latest stable GitHub release, verifies its SHA-256 and installs it. Settings and game assets stay.
- **Uninstall:** Windows Settings, then Apps, then Lilith 2. The app, shortcuts and its Claude hook are removed; settings (`%LOCALAPPDATA%\LilithRust`) and extracted assets (`%USERPROFILE%\LilithRip`) are kept for a reinstall.

On first start Lilith looks for the game in your Steam libraries. If it cannot find it, choose the folder that contains `Lilith_Data`. Preparation takes a few minutes, once.

## Controls

| Action | Control |
|---|---|
| App menu | Right-click the tray icon (it may be under the hidden-icons arrow). |
| Quick toolbar (Claude, GPT, music) | Right-click Lilith. |
| Move her | Drag her and let go: she falls onto the window title bar below, or the floor. |
| Voice volume | Mouse wheel over her. |
| Size | Ctrl + mouse wheel over her, or tray, then Settings, then Size. |
| More topics in her talk menu | Mouse wheel over her speech bubble. |
| Frame rate | Tray, then Settings, then Frame rate (60 / 120 / 144 / 200). |
| Tuck her away / bring her back | `Ctrl+Alt+C` |
| Chat | `Ctrl+Alt+L`, or tray, then Talk |
| Claude Code Drive mode | `Ctrl+Alt+K`, or type `/cc` and your request in her chat. |
| Outfit, screen, voice, language, quality, chatter | Tray, then Settings |
| Demo | Tray, then Demo (a one-minute tour, every animation, or the animation debugger) |

On a Mac, **Ctrl** is the Control key and **Alt** is Option: `Control+Option+C` tucks her away, `Control+Option+L` opens chat, `Control+Option+K` starts Drive mode. Her menu is the moon icon in the menu bar.

## Give Lilith a chat model

Chat runs locally through **Ollama with Llama 3.2** (`llama3.2:latest`). Her voice lines come from the game; the model only writes new text replies.

1. [Download Ollama for Windows](https://ollama.com/download/windows), install it and open it.
2. In PowerShell: `ollama pull llama3.2:latest`
3. Talk to her with **Ctrl+Alt+L**.

If Ollama is missing or has no model, her bubble says so and offers the setup steps. `LILITH_MODEL` picks another installed model, `LILITH_OLLAMA` another endpoint. Everything else works without a model.

## Claude Code

**Hooks (watching):** tray, then Settings, then Claude hook adds a hook to `~/.claude/settings.json` (backed up once as `settings.json.lilith-bak`). Lilith then reacts to prompts, edits, commands and notifications, and when Claude finishes she sums up its reply in one line; click her bubble to read the whole reply. The hook is a small native program (`lilith-hook.exe`) that trims each event before it reaches her on `127.0.0.1:47824`.

**Drive (talking to Claude through her):** `Ctrl+Alt+K` or `/cc ...` starts Claude Code in the folder you pick (tray, then Claude). She animates what Claude does, asks you on a card before any tool runs (2 minutes without an answer is a no), shows Claude's raw output in the Claude panel and narrates each turn. Claude also gets a few tools of hers (say, emote, ask, notify). Nothing is approved on its own.

## Voice

Lilith speaks with the original Japanese or Chinese recordings from your copy of the game (tray, then Settings, then Voice). AI-generated speech is off, as in 1.0.3.

## Local data and privacy

| Location or service | Used for |
|---|---|
| `%LOCALAPPDATA%\LilithRust\` | Settings, profile answers, her memory and mood, your day records, `lilith.log`. |
| `%USERPROFILE%\LilithRip\` | Extracted model, images, dialogue, voices and sound effects. |
| `%USERPROFILE%\.claude\settings.json` | The Claude hook, only when you turn it on. |
| `127.0.0.1:47824` | Local Claude event receiver (`LILITH_PORT` changes it). |
| `http://127.0.0.1:11434` | Ollama. |

Chat sends your conversation and her persona to the Ollama endpoint; with Claude hooks on, Claude's last reply is sent there too for her summary. Hook events can contain prompts, paths and commands and stay on your PC. App awareness reads the foreground app's name and window title locally (tray switch to turn it off). Review a copied log before sharing it.

## How 2.0 is built

1.0.3 was an Electron app: a Chromium renderer drawing her with PixiJS, a Node main process, and PowerShell helpers for Spotify and window watching, talking over IPC. 2.0 is one native process written in Rust:

| Crate | What it does |
|---|---|
| `lilith-app` | The app (`lilith-rs`): transparent click-through window, Spine rendering on Direct3D 11 + DirectComposition (wgpu on macOS/Linux), drag and gravity, speech bubble, toolbar, tray, chat box, cards, setup, audio, music, Claude Drive. |
| `lilith-life` | Her behaviour data: the game's dialogue graph, voice lines, moods, time-of-day rules, translations. |
| `lilith-core` | Settings and 1.0.x migration, profile, Claude hook installer and receiver, app awareness, day records, chat prompts, crash/startup stability. |
| `lilith-cc` | Claude Code Drive bridge: runs `claude -p` with stream-json, typed events, permission answers. |
| `lilith-hook` | The small native Claude hook (`lilith-hook.exe`) that forwards a trimmed event to `127.0.0.1:47824`. Replaces the Node script. |

Inside `lilith-app` a UI thread owns the windows and input, and a render thread runs her animation, behaviour and drawing; they share a few atomics and queues instead of IPC. `docs/ipc.md` maps every 1.0.3 IPC channel to its 2.0 owner, and `docs/RUST_MIGRATION_PLAN.md` is the plan the rewrite followed.

## Build from source

Rust (stable) with the `x86_64-pc-windows-gnu` target, on Windows or cross-compiled from Linux with MinGW:

```bash
cargo build --release --target x86_64-pc-windows-gnu -p lilith-app -p lilith-hook
cargo test -p lilith-core -p lilith-life -p lilith-cc
```

macOS and Linux (preview): `cargo build --release -p lilith-app -p lilith-hook` on the machine itself. `scripts/package-linux.sh` makes a tarball (`bin/`, `share/` with a `.desktop` entry), `scripts/package-macos.sh` makes an ad-hoc signed `Lilith.app` (menu bar only, no Dock icon). Linux build packages on Debian/Ubuntu: `libx11-dev libxkbcommon-x11-0 libgtk-3-dev libayatana-appindicator3-dev`. Differences from Windows: the bar, level pill, chat box and cards draw inside her window, the Claude panel is a text file opened in your editor, and audio plays through `afplay` / `pw-play` / `paplay` / `aplay`. `lilith-rs --headless-test out.png` checks the GPU path without the game files; `--window-test` opens the real window for 8 s.

Test aids on every platform: `--act tour|reel|debug|setup|chair|sleep|sit|lie|tuck` starts that scene, and the log (`lilith.log`) prints fps, worst frame and memory every 10 s. Tests that need the game files: `LILITH_RIP=<rip folder> cargo test -p lilith-app -- --ignored --test-threads=1`.

The installer is built with NSIS: `makensis -DVERSION=2.0.0 -DEXE=<lilith-rs.exe> -DHOOK=<lilith-hook.exe> -DEXTRACTOR=<extractor dir> -DOUT=<setup.exe> installer/lilith-rs.nsi`. The extractor is a PyInstaller build of `extract_lilith.py` (`scripts/build-extractor.py`, on Windows with Python 3.12). The 1.0.x Electron source stays in `lilith-pet/`.

| Environment variable | Purpose |
|---|---|
| `LILITH_GAME` | Installed game folder containing `Lilith_Data`. |
| `LILITH_RIP` | Extracted-data directory. |
| `LILITH_PYTHON` | Python for the extractor script when the bundled extractor is absent (source builds). |
| `LILITH_OLLAMA` | Ollama base URL; default is loopback. |
| `LILITH_MODEL` | Ollama model name. |
| `LILITH_PORT` | Local Claude hook port. |

## Troubleshooting and reports

- **No character:** confirm the game is installed, then read the preparation message or `%LOCALAPPDATA%\\LilithRust\\lilith.log`.
- **Chat has no response:** check Ollama is installed, a chat model is downloaded, and the configured endpoint is reachable. Include whether the tray shows Ollama running.
- **Character is off-screen:** use tray, then Settings, then Reset position, and report the display scale, selected size, monitor arrangement, outfit, and preceding steps.
- **Need diagnostics:** Tray → Copy log includes versions and recent log output. Review it for private information before sharing.

For a useful issue, include the app version, setup version, Windows version, display scale, reproduction steps, expected behavior, actual behavior, and a cropped screenshot when appropriate. See [CONTRIBUTING.md](CONTRIBUTING.md).

## Attribution and distribution status

This is an unofficial fan project, not affiliated with the game's developers or publisher. Buying or installing the game is not documented here as permission to redistribute its artwork or assets.

The project depends on Esoteric Software's Spine runtime under its [Spine Runtimes License](https://esotericsoftware.com/spine-runtimes-license), with conditions referring to the [Spine Editor License Agreement](https://esotericsoftware.com/spine-editor-license). It is not an MIT-licensed dependency. See [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) for the included notices and outstanding distribution questions. The project's own package metadata remains `UNLICENSED` unless the rights holder chooses a source-code license. No new license grant is implied by this README.

### If Lilith is silent

Scroll the mouse wheel up over her: the pill above her head shows her voice volume ("Voice: Off" means muted). Then check that tray, then Settings, then Voice is Japanese or Chinese, and Windows' volume mixer. Chat replies are text only.
