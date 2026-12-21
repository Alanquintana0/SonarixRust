#!/usr/bin/env bash
set -euo pipefail

if [ "$(uname -s)" != "Darwin" ]; then
    echo "Error: build-mac.sh must be run on macOS (detected $(uname -s))." >&2
    exit 1
fi

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

if ! command -v brew >/dev/null 2>&1; then
    echo "Error: Homebrew is required for GTK3 and GStreamer dependencies." >&2
    echo "Install with: brew install gtk+3 gstreamer gst-plugins-base gst-plugins-good gst-plugins-bad gst-plugins-ugly pkg-config" >&2
    exit 1
fi

BREW_PREFIX="$(brew --prefix)"
export PKG_CONFIG_PATH="$BREW_PREFIX/lib/pkgconfig:$BREW_PREFIX/share/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"

VERSION="$(grep -m1 '^version = ' Cargo.toml | sed 's/version = "\(.*\)"/\1/')"
ARCH="$(uname -m)"
OUT="$ROOT/target/release/bundle/macos"
APP="$OUT/Soranix.app"
DMG="$OUT/Soranix-${VERSION}-macOS-${ARCH}.dmg"

echo "==> Building soranix-native (macOS $ARCH release)..."
cargo build --release -p soranix-native

echo "==> Creating Soranix.app bundle..."
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
install -m755 target/release/soranix-native "$APP/Contents/MacOS/soranix-native"

if [ -f crates/soranix-native/assets/icons/icon-64.png ]; then
    cp crates/soranix-native/assets/icons/icon-64.png "$APP/Contents/Resources/soranix.png"
fi

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key>
    <string>Soranix</string>
    <key>CFBundleDisplayName</key>
    <string>Soranix</string>
    <key>CFBundleIdentifier</key>
    <string>com.soranix.native</string>
    <key>CFBundleVersion</key>
    <string>${VERSION}</string>
    <key>CFBundleShortVersionString</key>
    <string>${VERSION}</string>
    <key>CFBundleExecutable</key>
    <string>soranix-native</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>LSMinimumSystemVersion</key>
    <string>12.0</string>
    <key>NSHighResolutionCapable</key>
    <true/>
</dict>
</plist>
PLIST

echo "==> Creating DMG $DMG..."
rm -f "$DMG"
STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
cp -R "$APP" "$STAGE/"
ln -s /Applications "$STAGE/Applications"
hdiutil create -volname "Soranix" -srcfolder "$STAGE" -ov -format UDZO "$DMG"

(
    cd "$OUT"
    shasum -a 256 "$(basename "$DMG")" > "$(basename "$DMG").sha256"
    shasum -a 256 -c "$(basename "$DMG").sha256"
    ls -lh "$(basename "$DMG")"
)
