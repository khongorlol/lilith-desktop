# Third-party notices

## Lilith 2.0 (native)

### Game character and artwork

Lilith and the game's character assets belong to their original rights holders. This is an unofficial fan project. Lilith 2 reads animation, textures, audio and dialogue from the player's installed copy of *The NOexistenceN of Lilith* into `%USERPROFILE%\LilithRip`; none of it is in the source, the installer or the executables. The 2.0 app and installer icon (`crates/lilith-app/assets/icon.png`, `icon.ico`) is original art made for this project, not taken from the game.

### Spine runtime

Lilith 2 links the Spine C runtime through `rusty_spine` 0.8.0. It is distributed under the Spine Runtimes License Agreement, reproduced in full (with the notices of the code it includes) in `licenses/rusty_spine-LICENSE.txt` and installed with the app. That license allows integration either under Section 2 of the [Spine Editor License Agreement](https://esotericsoftware.com/spine-editor-license) (the distributor holds a Spine Editor license) or on the condition that each user of the product obtains their own Spine Editor license. Which basis applies to a public release is the publisher's decision; this file does not establish it.

### Rust crates

Linked into `Lilith2.exe` and `lilith-hook.exe` (from `Cargo.lock`, Windows target):

| License | Crates |
|---|---|
| (MIT OR Apache-2.0) AND Unicode-3.0 | unicode-ident 1.0.27 |
| 0BSD OR MIT OR Apache-2.0 | adler2 2.0.1 |
| Apache-2.0 OR MIT | autocfg 1.5.2, equivalent 1.0.3, indexmap 2.15.0 |
| MIT | libm 0.2.16, simd-adler32 0.3.10, texpresso 2.0.2, zmij 1.0.23 |
| MIT OR Apache-2.0 | cfg-if 1.0.5, chrono 0.4.46, crc32fast 1.5.6, fdeflate 0.3.7, flate2 1.1.11, hashbrown 0.17.2, itoa 1.0.19, num-traits 0.2.19, png 0.17.16, proc-macro2 1.0.107, pure-rust-locales 0.8.2, quote 1.0.47, regex 1.13.2, regex-automata 0.4.19, regex-syntax 0.8.12, serde 1.0.230, serde_core 1.0.230, serde_derive 1.0.230, serde_json 1.0.157, syn 2.0.119, syn 3.0.10, windows 0.61.3, windows-collections 0.2.0, windows-core 0.61.2, windows-future 0.2.1, windows-implement 0.60.2, windows-interface 0.59.3, windows-link 0.1.3, windows-link 0.2.1, windows-numerics 0.2.0, windows-result 0.3.4, windows-strings 0.4.2, windows-threading 0.1.0 |
| MIT OR Zlib OR Apache-2.0 | miniz_oxide 0.8.9, miniz_oxide 0.9.1 |
| MIT/Apache-2.0 | bitflags 1.3.2 |
| Unlicense OR MIT | aho-corasick 1.1.5, memchr 2.8.4 |
| Zlib | foldhash 0.2.0, zlib-rs 0.6.10 |

Each crate's license text is in its source package on crates.io.

### Extraction tool

The setup bundles `lilith-extractor`, a PyInstaller build of `extract_lilith.py` with Python and UnityPy 1.25.4 (versions in `scripts/extractor-requirements.txt`). Their notices are installed in `extractor\notices`. It contains no game data.

## Lilith 1.0.x (Electron, `lilith-pet/`)

### Game character and artwork

Lilith, the game character assets, and the game-derived face icon belong to their original rights holders. This is an unofficial fan project. The app reads animation, textures, audio, and dialogue from the player's installed copy of *The NOexistenceN of Lilith*; those extracted resources are excluded from the source archive and Windows packages.

The current local candidate includes a portrait icon copied from the game. Redistribution permission for that icon is not established by this repository. Public publication remains pending that decision.

### Spine runtime

`@esotericsoftware/spine-webgl` and `@esotericsoftware/spine-core` are version 4.2.43 and use the Spine Runtimes License, not the project's license. The exact copyright and license notices shipped with these packages remain in their `LICENSE` files in the application dependencies. Preserve them when distributing a build.

Integration and distribution are subject to the [Spine Runtimes License](https://esotericsoftware.com/spine-runtimes-license) and the referenced [Spine Editor License Agreement](https://esotericsoftware.com/spine-editor-license). A copy of the notice does not establish the developer's license entitlement. The applicable distribution basis is pending confirmation for this candidate.

### Electron and other dependencies

Electron and its bundled components carry their own licenses. Retain `LICENSE.electron.txt`, `LICENSES.chromium.html`, and dependency license files included by the packager. The lockfile records the exact build dependencies; their licenses do not grant rights to the game's artwork or to the project's own code.

Windows builds include a private Python extraction runtime built with PyInstaller. UnityPy is pinned to 1.25.4; the complete dependency versions are recorded in scripts/extractor-requirements.txt. Python and installed package notices are retained under resources/extractor/notices. Bundling the extraction tool does not bundle the game model, dialogue, textures, or audio.

### Local AI speech

`sherpa-onnx-node` and `sherpa-onnx-win-x64` 2.0.1 declare Apache-2.0 licenses. Preserve native dependency notices, including ONNX Runtime and its bundled third-party notices, when packaging. The separately downloaded [Kokoro-82M v1.1-zh](https://huggingface.co/hexgrad/Kokoro-82M-v1.1-zh) model is Apache-2.0; its LICENSE remains in the installed model directory. The pinned sherpa-onnx model archive is downloaded from its official tts-models release, not bundled into the repository. Stock presets are used without training on or cloning the game's actor.

### Qwen local speech

The active development speech engine uses qwen-tts 0.1.1 and Qwen3-TTS-12Hz-0.6B-Base, provided under Apache-2.0 by the Qwen team: https://github.com/QwenLM/Qwen3-TTS . The model is downloaded separately at revision 5d83992436eae1d760afd27aff78a71d676296fc. Preserve its model card and package notices. PyTorch, TorchAudio, Transformers and other runtime dependencies retain their own licenses in the isolated Python environment. The voice reference WAVs were generated by Qwen VoiceDesign and approved by the user; they contain no extracted game audio. Previous sherpa/Kokoro notices above describe the earlier prototype.

## Project source

No open-source license has been selected for this project's own implementation. `UNLICENSED` in package metadata records that absence; it does not replace or override any third-party license. Publication and source licensing decisions are recorded in [Release preparation](docs/RELEASE.md).
