#!/usr/bin/env bash
# Cross-compile MuseBrowser.exe (Windows x64, MSVC) from Linux.
# Needs: rustup, clang, lld and cargo-xwin (cargo install cargo-xwin).
set -euo pipefail
cd "$(dirname "$0")"
export PATH="$HOME/.cargo/bin:$PWD/.tools/bin:$PATH"

rustup target add x86_64-pc-windows-msvc
cargo xwin build --release -p muse-browser --target x86_64-pc-windows-msvc
cp target/x86_64-pc-windows-msvc/release/MuseBrowser.exe ./MuseBrowser.exe

# Embed icon + DPI manifest (editpe runs on Linux, edits the PE).
(cd .tools/embed-icon && cargo build --release)
.tools/embed-icon/target/release/embed-icon ./MuseBrowser.exe assets/icon.ico

echo "Pronto: ./MuseBrowser.exe"
