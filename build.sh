#!/usr/bin/env bash
# LOGIX build script (Linux/macOS, plus Windows cross-compile).
#
#   ./build.sh            native release build  -> target/release/logix (+ demos/)
#   ./build.sh --windows  Windows .exe via MinGW gnullvm
#                          -> target/x86_64-pc-windows-gnullvm/release/logix.exe (+ demos/)
#
# CARGO_TARGET_DIR is pinned to the project's own target/ dir so a global
# cargo target-dir setting cannot silently redirect the output elsewhere.
#
# Cross-compile prerequisites (one time):
#   - llvm-mingw (clang + mingw-w64 CRT), e.g. from
#     https://github.com/mstorsjo/llvm-mingw/releases
#   - export PATH="$HOME/tools/llvm-mingw/bin:$PATH"
set -euo pipefail
ROOT="$(cd "$(dirname "$0")" && pwd)"
export CARGO_TARGET_DIR="$ROOT/target"
cd "$ROOT"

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
    OUT="$CARGO_TARGET_DIR/x86_64-pc-windows-gnullvm/release"
else
    echo "Building logix (native release)..."
    cargo build --release
    OUT="$CARGO_TARGET_DIR/release"
fi

echo
echo "Built: $OUT/logix$( [[ "${1:-}" == "--windows" ]] && echo '.exe' )"

# Bundle the demo circuits next to the binary.
if [[ -d "$ROOT/demos" ]]; then
    mkdir -p "$OUT/demos"
    cp -r "$ROOT/demos/." "$OUT/demos/"
    echo "Demos: $OUT/demos/"
fi
