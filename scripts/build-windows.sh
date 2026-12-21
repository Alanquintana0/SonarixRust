#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

echo "==> Cross-compiling soranix-native for Windows x86_64 (MinGW)..."
env -u PKG_CONFIG_PATH -u PKG_CONFIG_SYSROOT_DIR -u PKG_CONFIG_LIBDIR \
    PATH="$ROOT/target/win/usr/bin:$PATH" \
    CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc \
    TARGET_PKG_CONFIG_SYSROOT_DIR="$ROOT/target/win" \
    TARGET_PKG_CONFIG_LIBDIR="$ROOT/target/win/ucrt64/lib/pkgconfig" \
    TARGET_PKG_CONFIG_ALLOW_CROSS=1 \
    CARGO_PROFILE_RELEASE_OPT_LEVEL=1 \
    cargo build --release -p soranix-native --target x86_64-pc-windows-gnu

echo "==> Staging stripped Windows binary and packing Installer + Portable EXEs..."
(
    cd "$ROOT/target/win"
    cp ../x86_64-pc-windows-gnu/release/soranix-native.exe portable-player.exe
    usr/bin/x86_64-w64-mingw32-strip --strip-unneeded portable-player.exe
    cp portable-player.exe package/bin/Soranix.exe

    export NSISDIR="$PWD/usr/share/nsis"
    usr/bin/makensis -V2 portable.nsi
    usr/bin/makensis -V2 setup.nsi
)

echo "==> Verifying SHA-256 checksums..."
(
    cd "$ROOT/target/release/bundle/windows"
    sha256sum *.exe > SHA256SUMS
    sha256sum -c SHA256SUMS
    ls -lh
)
