#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

if [ -f "$HOME/.local/share/soranix-sdk/env" ]; then
    # shellcheck disable=SC1091
    source "$HOME/.local/share/soranix-sdk/env"
fi

VERSION="$(grep -m1 '^version = ' Cargo.toml | sed 's/version = "\(.*\)"/\1/')"
TOOLS="$ROOT/target/appimage-tools"
OUT="$ROOT/target/release/bundle/appimage"
NAME="Soranix-Native_${VERSION}_x86_64.AppImage"

if [ ! -f "$TOOLS/native-dir" ]; then
    echo "Error: $TOOLS/native-dir not found. Run target/appimage-tools/native-bundle.sh first." >&2
    exit 1
fi

APP="$(cat "$TOOLS/native-dir")"

echo "==> Building soranix-native (Linux release)..."
cargo build --release -p soranix-native

echo "==> Staging binary into $APP..."
install -m755 target/release/soranix-native "$APP/usr/bin/soranix-native"
strip --strip-unneeded "$APP/usr/bin/soranix-native"
"$TOOLS/ld/squashfs-root/usr/bin/patchelf" --set-rpath '$ORIGIN/../lib' "$APP/usr/bin/soranix-native"

mkdir -p "$OUT"
echo "==> Packing $NAME..."
ARCH=x86_64 "$TOOLS/ai/squashfs-root/AppRun" \
    --runtime-file "$TOOLS/runtime-x86_64" \
    --mksquashfs-opt=-processors --mksquashfs-opt=2 \
    "$APP" "$OUT/$NAME"

chmod +x "$OUT/$NAME"
(
    cd "$OUT"
    sha256sum "$NAME" > "$NAME.sha256"
    sha256sum -c "$NAME.sha256"
    ls -lh "$NAME"
)
