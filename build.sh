#!/usr/bin/env bash
# LOGIX build script (Linux/macOS, plus Windows cross-compile).
#
#   ./build.sh            native release build  -> target/release/logix
#   ./build.sh --windows  Windows .exe via MinGW gnullvm
#                          -> target/x86_64-pc-windows-gnullvm/release/logix.exe
#
# Cross-compile prerequisites (one time):
#   - llvm-mingw (clang + mingw-w64 CRT), e.g. from
#     https://github.com/mstorsjo/llvm-mingw/releases
#   - export PATH="$HOME/tools/llvm-mingw/bin:$PATH"
set -euo pipefail
cd "$(dirname "$0")"

command -v cargo >/dev/null 2>&1 || {
    echo "ERROR: cargo not found. Install Rust from https://rustup.rs/." >&2
    exit 1
}

if [[ "${1:-}" == "--windows" ]]; then
    command -v x86_64-w64-mingw32-gcc >/dev/null 2>&1 || {
        echo "ERROR: x86_64-w64-mingw32-gcc not found." >&2
        echo "Install llvm-mingw and export PATH=\"\$HOME/tools/llvm-mingw/bin:\$PATH\"." >&2
        exit 1
    }
    echo "Building logix for Windows (x86_64-pc-windows-gnullvm)..."
    cargo build --release --target x86_64-pc-windows-gnullvm
    echo
    echo "Built: target/x86_64-pc-windows-gnullvm/release/logix.exe"
else
    echo "Building logix (native release)..."
    cargo build --release
    echo
    echo "Built: target/release/logix"
fi
