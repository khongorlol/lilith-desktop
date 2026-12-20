# IPC contract of 1.0.3 (preload.js) and where it goes in 2.0

Source: `lilith-pet/preload.js` and the `onPet` / `handlePet` / `webContents.send` calls in `lilith-pet/main.js` at `b526f53`.
In 2.0 there is no IPC: the renderer and main process become crates in one process, so each channel below becomes a
function call or an event on an in-process channel. This table is the parity list for that wiring.

Coordinates are DIP in 1.0.3. In 2.0 window math is physical pixels (plan section 5); converting is the owner's job.

## Renderer -> main (`ipcRenderer.send`, fire and forget)

| Channel | Args | 1.0.3 behaviour | 2.0 owner |
|---|---|---|---|
| `hover` | `over: bool` | `setIgnoreMouseEvents(!over, {forward:true})` (click-through outside her alpha) | lilith-app (hit test on her alpha in-process) |
| `drag-start` | `origin` {x,y} grab point | 60 Hz `setInterval` moving the window, sends `drag-motion` | lilith-app: SetCapture + SetWindowPos per WM_MOUSEMOVE |
| `drag-end` | | stop drag timer, `fall()` unless tucked | lilith-app (time-based fall) |
| `chat` | `text` | music word -> media control, else Ollama `speak(text,'chat')` | lilith-chat (+ `/cc` routing to lilith-cc) |
| `fatal` | `msg` | error box, quit | lilith-app |
| `untuck` | | `setTucked(false)` | lilith-win |
| `demo-frame` | `size` | demo tour resizes window | lilith-life (demo) |
| `demo-drop` | | lift her up, gravity | lilith-life |
| `demo-tuck` | `on` | `setTucked(on)` | lilith-life -> lilith-win |
| `demo-done` | | demo flag off, rebuild menu | lilith-life |
| `toolbar` | `a` action name | toolbar buttons (chat, tuck, menu...) | lilith-ui |
| `outfit-changed` | `o` | remember outfit, rebuild menu | lilith-pet |
| `walk-step` | `dx` | move window, `walk-blocked` at edge | lilith-life + lilith-win |
| `sit` | `px, floor` | find window to sit on, `sit-moved` | lilith-win |
| `ai-speech-setting` | `key, value` | Kokoro setting change | lilith-voice |
| `ai-speech-playback` | `status` | playback status for the menu | lilith-voice |
| `alive` | `drew: bool` | heartbeat; resets startup fail count when it drew | lilith-app (stability) |
| `no-frame` | | startup step: reload / low / fatal | lilith-app (`stability::startup_step`) |
| `save-profile` | `p` | `profile.clean`, save settings | lilith-core::profile |
| `focus` | | show + focus window | lilith-app |
| `set-lang` | `tag` | change language, reload lines | lilith-i18n |
| `bubble-click` | `action` | e.g. `reply`: show Claude's last message in full | lilith-ui |

## Renderer -> main (`ipcRenderer.invoke`, returns a value)

| Channel | Returns | 2.0 owner |
|---|---|---|
| `assets` | asset index of the rip (spine, voices, dialogue) | lilith-pet / lilith-audio loaders |
| `desk` | desk geometry for sit/lie (windows under her) | lilith-win |

## Main -> renderer (`webContents.send`)

| Channel | Payload | 2.0 owner (producer) |
|---|---|---|
| `config` | `{voice, dayCycle, listen, profile, lang, langs, aiSpeech{enabled,ready,en,zh,speed,voices,status}, chatter, clockClothes, appAware, since}` | lilith-core::settings |
| `music` | now playing or null | lilith-media |
| `point` | `{file, dir: -1|1}` | lilith-app (recent files) |
| `cursor` | `{x, y}` window-relative, 20 Hz, only on change | lilith-win |
| `farewell` | | lilith-app (quit) |
| `sys` | `{idle}` every 15 s, or `{ev: lock|unlock|suspend|resume}` | lilith-win |
| `day` | `DayEvent` (`hours` / `break` / `lunch`) | lilith-core::day |
| `app` | app kind/name in front | lilith-core::apps + lilith-win |
| `private` | `bool` private window in front | lilith-core::apps |
| `tuck-complete` | `{on}` | lilith-win |
| `tuck` | `{on, side}` | lilith-win |
| `drag-motion` | `{x, y}` delta for hair physics | lilith-app, same frame (no IPC lag) |
| `test-voice` | | lilith-audio |
| `ai-speech` | `{...chunk, text, streamId}` | lilith-voice |
| `ai-speech-stop` | | lilith-voice |
| `ai-speech-status` | status | lilith-voice |
| `controls-blur` | | lilith-ui |
| `setup` | | lilith-ui (setup card) |
| `walk-blocked` | | lilith-win |
| `demo` | `'stop'` etc. | lilith-life |
| `notice` | `{text, ms, action, anim}` | lilith-ui |
| `bubble-action` | `'reply'` | lilith-ui |
| `perch-lost` / `perch-gone` | | lilith-win |
| `outfit` | outfit id | lilith-pet |
| `landed` | `{perched}` | lilith-app |
| `sit-moved` | `{ok, up}` | lilith-win |
| `claude` | slimmed hook event (`slim`) | lilith-core::receiver |
| `open-chat` | | lilith-app (Ctrl+Alt+L) |
| `say-start` / `say-token` / `say-end` / `say-error` | Ollama stream; token text; error text | lilith-chat |
