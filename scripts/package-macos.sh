#!/usr/bin/env bash
# macOS app bundle (run on a Mac with Xcode command line tools): Lilith.app with lilith-rs + lilith-hook in
# Contents/MacOS and the extractor in Contents/Resources. LSUIElement keeps her out of the Dock (menu bar icon only).
# Unsigned: first launch needs right-click > Open (or `xattr -dr com.apple.quarantine Lilith.app`).
# Universal binary: TARGETS="aarch64-apple-darwin x86_64-apple-darwin" scripts/package-macos.sh
set -euo pipefail
cd "$(dirname "$0")/.."
ver=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
targets=${TARGETS:-$(rustc -vV | sed -n 's/^host: //p')}
app=target/dist/Lilith.app
rm -rf "$app"; mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
for bin in lilith-rs lilith-hook; do
  files=()
  for t in $targets; do
    cargo build --release --target "$t" -p lilith-app -p lilith-hook
    files+=("target/$t/release/$bin")
  done
  lipo -create "${files[@]}" -output "$app/Contents/MacOS/$bin"
done
cp extract_lilith.py lilith_text.py "$app/Contents/Resources/"
# bundled extractor (PyInstaller, no Python needed by the player); built for this Mac's architecture
python3 scripts/build-extractor.py
cp -R target/extractor/lilith-extractor "$app/Contents/Resources/extractor"
iconset=$(mktemp -d)/lilith.iconset; mkdir -p "$iconset"
for s in 16 32 128 256 512; do
  sips -z $s $s crates/lilith-app/assets/icon.png --out "$iconset/icon_${s}x${s}.png" >/dev/null
  sips -z $((s*2)) $((s*2)) crates/lilith-app/assets/icon.png --out "$iconset/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$iconset" -o "$app/Contents/Resources/lilith.icns"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>Lilith</string>
  <key>CFBundleDisplayName</key><string>Lilith</string>
  <key>CFBundleIdentifier</key><string>io.github.khongorlol.lilith-desktop</string>
  <key>CFBundleVersion</key><string>$ver</string>
  <key>CFBundleShortVersionString</key><string>$ver</string>
  <key>CFBundleExecutable</key><string>lilith-rs</string>
  <key>CFBundleIconFile</key><string>lilith</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>LSUIElement</key><true/>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSAppleEventsUsageDescription</key><string>Lilith reads what Spotify or Music is playing and controls playback from her bar.</string>
</dict></plist>
PLIST
codesign --force --deep --sign - "$app" 2>/dev/null || true   # ad-hoc signature: Apple Silicon refuses unsigned binaries
(cd target/dist && ditto -c -k --keepParent Lilith.app "Lilith-$ver-macos.zip")
echo "target/dist/Lilith-$ver-macos.zip"
