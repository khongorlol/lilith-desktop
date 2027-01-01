#!/usr/bin/env bash
# Linux tarball: bin/lilith-rs + bin/lilith-hook, share/lilith-desktop/{extract_lilith.py,lilith_text.py},
# a .desktop entry and the icon. Unpack anywhere (or into ~/.local) and run bin/lilith-rs.
# Runtime needs: an X11 session (or XWayland), Vulkan or GL drivers, libxkbcommon-x11, GTK 3 + libayatana-appindicator
# for the tray, python3 for the one-time asset extraction; optional zenity/kdialog, pw-play/paplay/aplay, xclip.
set -euo pipefail
cd "$(dirname "$0")/.."
ver=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
arch=$(uname -m)
cargo build --release -p lilith-app -p lilith-hook
out=target/dist/lilith-desktop-$ver-linux-$arch
rm -rf "$out"; mkdir -p "$out/bin" "$out/share/lilith-desktop" "$out/share/applications" "$out/share/icons/hicolor/256x256/apps"
cp target/release/lilith-rs target/release/lilith-hook "$out/bin/"
cp extract_lilith.py lilith_text.py "$out/share/lilith-desktop/"
python3 scripts/build-extractor.py   # bundled extractor: no Python needed by the player
cp -r target/extractor/lilith-extractor "$out/share/lilith-desktop/extractor"
cp crates/lilith-app/assets/icon.png "$out/share/icons/hicolor/256x256/apps/lilith-desktop.png"
cp README.md THIRD_PARTY_NOTICES.md "$out/share/lilith-desktop/"
cp -r licenses "$out/share/lilith-desktop/"
cat > "$out/share/applications/lilith-desktop.desktop" <<DESK
[Desktop Entry]
Type=Application
Name=Lilith
Comment=Desktop companion
Exec=lilith-rs
Icon=lilith-desktop
Terminal=false
Categories=Game;
DESK
tar -C target/dist -czf "$out.tar.gz" "$(basename "$out")"
echo "$out.tar.gz"
