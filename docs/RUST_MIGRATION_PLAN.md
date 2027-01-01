# Lilith Desktop: complete Rust migration plan

Audited 2026-12-19 against `b526f53` (v1.0.3). Claude Code on the machine: 2.1.341.
Decision: full native Rust app, every current feature kept. No Electron, no Tauri, no resident Chromium, Node or PowerShell.

## 0. Goals

| Goal | Target |
|---|---|
| Memory hard cap | **300 MB** private bytes, Lilith process tree, idle 5 min after start |
| Memory aim | <= 200 MB idle |
| Features | 100% parity with 1.0.3 (section 3 checklist) + Claude Code Drive mode |
| Dragging | follows cursor with no visible lag or judder at the panel's refresh rate (section 5) |
| Rust share | ~92% of shipped code; the rest stays Python/NSIS only where Rust has no mature equivalent |

Not counted in the cap: Ollama (separate app) and the `claude` CLI child (a Node app, 150-300 MB alone).
Over the cap = release not published. `scripts/measure.ps1` output goes in RELEASE.md every release.

**On-demand only** (load on use, unload on idle, so idle stays low):
- Kokoro TTS engine (model.onnx ~300 MB+ on disk): unload 60 s after last utterance.
- Claude panel WebView2 window: created on open, destroyed on close.
- `claude` child: exits after 10 min idle, `--resume` restores the session.
- Python workers (extractor, Qwen voice): spawned for the job, exit after.
- Spine atlas pages: decode, upload to GPU, drop CPU copy. Page sizes not measured yet (assets read from the Steam copy); a 4096x4096 RGBA page is 64 MB if kept.

**Idle budget (estimates, verified in the Phase 1 spike):**

| Item | MB |
|---|---|
| Rust core: tokio, hook receiver, settings/day/profile/mood, Win32 hooks | 15 |
| wgpu device + D3D driver | 40-70 |
| Spine skeleton/animation data | 10-20 |
| egui bubbles/menus + CJK font subset | 15-25 |
| Audio (rodio output stream + clip cache, capped 16 MB) | 10-20 |
| **Typical** | **~100-150** |
| Cap | 300 |

Fallback if the GPU driver alone eats too much: CPU-render Spine with `tiny-skia` into `UpdateLayeredWindow`. Decided in the Phase 1 spike by measuring both.

## 1. Audit

### Measured footprint (1.0.3 running, private bytes)

| Process | Private MB |
|---|---|
| Lilith.exe main (Node/Electron) | 41 |
| Lilith.exe gpu-process | 147 |
| Lilith.exe renderer (Spine WebGL + UI) | 154 |
| Lilith.exe utility x2 | 21 |
| powershell.exe `windows-watch.ps1` + `spotify.ps1` | 230 |
| **Total** | **593** |

Measured with AI voice off (`aiSpeech: false`), so Kokoro was not loaded.

### Code inventory

| Layer | Lines | Goes to |
|---|---|---|
| Main process JS (main.js + 17 modules) | 2047 | `lilith-core`, `lilith-win`, `lilith-app` |
| Renderer JS (pet, life, alive, dialogue, setup, demo, timefit, i18n) | 2643 | `lilith-pet`, `lilith-ui` |
| PowerShell (windows-watch, spotify, qwen-setup) | ~200 | `lilith-win`, `lilith-media`, Rust installer step |
| build/update.ps1, installer.nsh | ~300 | kept (runs only during install/update) |
| Python: extract_lilith.py, lilith_text.py, qwen-worker.py, qwen-download.py | ~210 | kept, on demand (section 6) |

## 2. Target architecture

```
lilith-desktop/
  Cargo.toml                 workspace
  crates/
    lilith-app/      main exe: window, frame loop, tray, hotkeys, single instance, crash/startup steps (stability.js)
    lilith-pet/      Spine (rusty_spine) render + physics, outfits, quality levels; ports pet.js
    lilith-life/     behaviour/state machines: life.js, alive.js (mood decay, sulk, doze), timefit.js, demo.js, day cycle
    lilith-ui/       egui: bubbles, chat input, setup card, notices, right-click/tray menus, settings
    lilith-i18n/     i18n.js tables + dialogue lines_<lang>.json loader, {placeholders}
    lilith-win/      Win32: window z-order/bounds (perch), foreground app, fullscreen detect, idle, power, lock, DPI
    lilith-media/    GlobalSystemMediaTransportControls (Spotify and any player), music words
    lilith-audio/    rodio + symphonia: game voice mp3 clips, sfx, WAV voices
    lilith-voice/    sherpa-onnx Kokoro TTS + model download/sha256 (speech*.js)
    lilith-chat/     Ollama client (pick/stream/launch), persona + CLAUDE_OPEN/CLOSED prompts, history
    lilith-cc/       Claude Code Drive bridge (stream-json)
    lilith-mcp/      MCP server Claude talks to (rmcp)
    lilith-hook/     hook exe replacing lilith-hook.js (std only, no Node)
    lilith-core/     settings, profile, day.json, apps.js classification, presence, hook receiver, recent files, log
  python/            extract_lilith.py, lilith_text.py, qwen-*.py (unchanged, on demand)
  installer/         installer.nsh, update.ps1 (unchanged flow, per AGENTS.md)
```

One process at idle. Audio decode, TTS and Ollama streaming run on worker threads; nothing blocks the frame thread.

## 3. Feature parity checklist (every item must pass before 2.0.0 ships)

Window and movement
- [ ] Transparent, always-on-top toggle, undecorated, per-pixel click-through (hover hit test on her alpha)
- [ ] Sizes (mini etc.), display choice (by id / primary / largest), remembered position per display
- [ ] Drag, fall with gravity, land on taskbar/work area, catch mid-fall (smooth, section 5)
- [ ] Perch on window title bars, perch-lost / perch-gone when the window moves/closes
- [ ] Walk, walk-blocked at edges, sit on windows (sit-moved), sofa/bed frames
- [ ] Tuck / untuck (Ctrl+Alt+C), auto-tuck on fullscreen apps (hideFullscreen), fullDismissed
- [ ] Multi-monitor + mixed DPI moves without size creep
- [ ] Quality auto/high/low, startup steps: retry, then low textures, then error (stability.js)

Character
- [ ] Spine render, hair physics fed by window motion, all animations/skins
- [ ] Outfits, clock clothes (pajamas 21:00-08:00), restore after setup gestures
- [ ] Life behaviours: idle chains, sway, snack, sit, lie, sleep with blanket, wake, stand-up, sparkle teleport
- [ ] Mood (half-life decay, pats, drags, pokes, sulk/forgive, doze), persisted (was localStorage)
- [ ] Birthday party, greetings, farewell, lock/unlock/suspend/resume reactions, idle detection
- [ ] App awareness: foreground app kind, private apps never named, day.json usage stats
- [ ] Timefit, day cycle, lunch/break/stretch reminders, chatter chatty/normal/quiet

Voice and text
- [ ] Game voice clips (cn/en/jp as available), hello clips, sfx, test voice
- [ ] Dialogue lines per language, placeholders ({song}, {years}...), i18n for all UI
- [ ] Kokoro AI speech (en/zh voices, speed, device auto), model download with sha256 + size check
- [ ] Qwen voice worker (optional, Python, on demand)

Chat and integrations
- [ ] Ollama: model pick (LILITH_MODEL, lilith*, llama3.2), streaming bubble, history 20, launch `ollama serve`, 20 s health refresh
- [ ] Ctrl+Alt+L open chat, music words in chat, media controls + now playing
- [ ] Claude Code Watch: hooks install/uninstall (merge-only, backup, path checks), receiver 127.0.0.1:47824, slim() limits
- [ ] Claude presence detection (bool only), CLAUDE_OPEN/CLOSED prompt switch
- [ ] Recent files menu (edit marker), open file
- [ ] Tray/right-click menu: every item in main.js buildMenu (Claude CLI, Codex CLI, Claude web, GPT web, talk, listen, settings, reset, demo tour/reel/stop, copy log, quit)
- [ ] First run: Steam library scan, extractor run, setup card, profile (name/age/gender/birthday), language

Release
- [ ] NSIS installer, setup updater, uninstall controls, deleteAppDataOnUninstall=false
- [ ] settings.json / day.json / profile read from existing userData path (no data loss on upgrade)
- [ ] Logs + copy log, LILITH_PORT / LILITH_OLLAMA / LILITH_MODEL env vars

New in 2.0: Claude Code Drive mode (section 4).

Each item gets a manual check line in RELEASE.md: observed / not observed, per AGENTS.md.

## 4. Claude Code wrapper

### Two modes
- **Watch** (exists): hooks from Claude sessions you run in a terminal. Same events, now via `lilith-hook.exe`.
- **Drive** (new): Lilith owns a Claude Code process; you talk to Claude through her.

### Drive process
```
claude -p --input-format stream-json --output-format stream-json --verbose --include-partial-messages
       --permission-mode default --permission-prompts host
       --mcp-config <userData>/lilith-mcp.json
       --append-system-prompt-file <userData>/lilith-cc.md
       [--resume <session-id>]
```
All flags confirmed in `claude --help` on 2.1.341. `lilith-cc` writes user turns to stdin, parses stdout into typed events (`SystemInit`, `AssistantDelta`, `ToolUse`, `ToolResult`, `PermissionRequest`, `Result{cost, duration, session_id}`) and answers permission control requests. Message shapes come from recorded fixtures (Phase 0), not assumptions. Fallback if the host control protocol is unstable: `--permission-prompt-tool mcp__lilith__approve`.

### Routing
Explicit only: `Ctrl+Alt+K` or chat starting with `/cc` / `/claude`. Everything else is Ollama persona chat. Workspace picker (recent folders + pick), session id per workspace, "continue last" = `--resume`.

### Presentation
- Raw Claude output in the Claude panel (on-demand WebView2), verbatim.
- Lilith's bubble: short narration from local Ollama using only structured state (tool, file basename, pass/fail, cost). CLAUDE_OPEN now receives verified live state.
- Tool events drive animations: Edit/Write typing, Bash waiting, Result stretch, error worried.
- Permission requests: bubble with Allow / Deny / Allow for this session + exact command/path. Bash never auto-approved. Timeout = deny.

### MCP tools for Claude (Drive sessions only)
`lilith_say(text)`, `lilith_emote(name)` (fixed list), `lilith_ask(question, choices[])`, `lilith_notify(title, body)`.

### Safety
Kill switch (tray + long-press Ctrl+Alt+K: interrupt, kill tree after 3 s). `total_cost_usd` shown per result, optional per-session budget pause.

## 5. Smooth dragging

### Why 1.0.3 drags rough (main.js `drag-start`)
1. Position is polled with `setInterval(step, 1000/60)`: not tied to the display's vsync, and Electron timers jitter, so on a high-refresh panel she moves in uneven steps.
2. Each tick calls `getBounds` twice + `setBounds` with size (Electron's DPI rounding workaround), which is a full SetWindowPos with resize.
3. Hair physics gets the motion delta over IPC to the renderer, one frame late.
4. Falling uses a fixed-interval timer, so speed depends on tick timing.

### Native design
- Drag start: `SetCapture`. On every `WM_MOUSEMOVE` (and `WM_INPUT` raw mouse for high-poll mice) call `SetWindowPos(hwnd, 0, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE)` immediately: the window moves at mouse rate, independent of rendering. Size is never passed while moving, so DPI size creep cannot happen.
- Window position offset is computed in physical pixels from the grab point; per-monitor DPI v2 aware process.
- Crossing to a monitor with a different DPI: handle `WM_DPICHANGED` once, keep the pet's physical size from settings, keep the cursor-to-grab offset.
- Frame loop: render on vsync (wgpu `PresentMode::Fifo`, or `DwmFlush` for the tiny-skia path). Each frame reads the current window position and feeds the delta to `skeleton.physicsTranslate` in the same frame, no IPC.
- Fall: time-based physics (`v += g*dt`, `y += v*dt`, dt from the frame clock, clamped to 50 ms) so it looks the same at 60/144/240 Hz.
- Drag end: `ReleaseCapture`, start fall from current position.
- Rejected: OS native caption drag (`WM_NCLBUTTONDOWN, HTCAPTION`). Its modal loop blocks per-frame perch/tuck checks and mouse-up handling.

### Acceptance
- Drag on the Razer Blade panel at native refresh and on a 60 Hz external monitor: no visible lag between cursor and grab point, no stutter (screen recording at 60 fps reviewed frame by frame).
- Cross a DPI boundary while dragging: size unchanged, grab point stays under cursor.
- Hair reacts in the same frame as the move.

## 6. Deliberately not doing
- Not porting `extract_lilith.py` / `lilith_text.py`: UnityPy has no mature Rust equivalent. One-time setup tool, kept as the PyInstaller exe, spawned only during first run.
- Not porting `qwen-worker.py`: torch-based. Kept optional, spawned on demand, exits after use.
- Not rewriting `update.ps1` / NSIS: run only during install/update, never resident.
- No Tauri / Electron intermediate: cannot meet the memory cap, would be throwaway.
- No LLM routing between chat and Claude.
- No throw/fling momentum on drag release: not in 1.0.3, not requested.

## 7. Phases

| Phase | Work | Exit criteria |
|---|---|---|
| 0 Baseline (2 days) | measure.ps1; IPC contract from preload.js -> docs/ipc.md; record Claude stream-json fixtures; Cargo workspace + CI build/test in windows-build.yml | baseline in RELEASE.md, fixtures committed |
| 1 Spike (3 days) | transparent click-through window + Spine idle + smooth drag/fall; wgpu vs tiny-skia measured | < 120 MB, drag acceptance (section 5) passes |
| 2 Engine | lilith-pet full Spine: all anims, skins, outfits, physics, quality levels | visual parity side by side with 1.0.3 |
| 3 Life | lilith-life + lilith-audio + lilith-i18n: behaviours, mood, day cycle, voice clips, dialogue | parity checklist "Character" + "Voice and text" |
| 4 Desktop | lilith-win, lilith-media, perch, walk, tuck, fullscreen, multi-monitor, tray/menus, hotkeys | parity "Window and movement" |
| 5 Chat + Claude | lilith-chat (Ollama), lilith-voice (Kokoro), lilith-hook, Watch mode, Drive mode (lilith-cc, lilith-mcp) | parity "Chat and integrations", Drive replay tests pass |
| 6 First run + release | Steam scan, extractor, setup card, profile, userData migration, NSIS, updater | full checklist, measure.ps1 <= 300 MB (aim 200), released as 2.0.0 |

1.0.x Electron stays the released build until Phase 6 passes. No partial releases of the Rust app.

## 8. Verification
- `cargo test` per crate; JS asserts in settings/day/apps/stability/firstrun/slim/claude ported 1:1 as Rust tests.
- `lilith-cc` replay tests on recorded fixtures (no network, no cost).
- Behaviour state machines tested headless with a fake clock (mood decay, clock outfit, sulk timers).
- measure.ps1 before/after every phase from Phase 1.
- Visual, drag and installer checks reported as observed or not observed, never assumed.
