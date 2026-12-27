#!/usr/bin/env bash
# Install the native development environment on Debian/Ubuntu (also used by CI).
set -euo pipefail

usage() {
    echo 'Usage: bash scripts/setup-linux.sh [--system-only] [--legacy]'
    echo '  --system-only  Install system packages only; do not touch Rust.'
    echo '  --legacy       Also install the legacy Tauri webview dependencies.'
}

system_only=false
legacy=false
for arg in "$@"; do
    case "$arg" in
        --system-only) system_only=true ;;
        --legacy) legacy=true ;;
        -h|--help) usage; exit 0 ;;
        *) usage >&2; exit 2 ;;
    esac
done

if [[ $(uname -s) != Linux ]] || ! command -v apt-get >/dev/null; then
    echo 'This setup supports Debian/Ubuntu and compatible apt-based Linux systems.' >&2
    exit 1
fi

if (( EUID == 0 )) && [[ $system_only == false ]]; then
    echo 'Run this script as your regular user (not sudo); only apt needs root.' >&2
    exit 1
fi

root=()
if (( EUID != 0 )); then
    root=(sudo)
fi

legacy_packages=()
if [[ $legacy == true ]]; then
    legacy_packages=(libwebkit2gtk-4.1-dev libayatana-appindicator3-dev)
fi

# Keep the CI and local native build dependencies in one place.
# ALSA/JACK/PipeWire: audio and MIDI; libclang: the FFmpeg bindings (its libraries come from
# fetch-ffmpeg.sh, and the ffmpeg program makes test videos); libdrm: its libva; rpm: what the rpm
# package needs.
# GTK, Wayland and xkbcommon: desktop; CMake: Ableton Link.
"${root[@]}" apt-get update
"${root[@]}" apt-get install -y --no-install-recommends \
    git curl ca-certificates build-essential pkg-config libssl-dev libxdo-dev libdbus-1-dev \
    libgtk-3-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev librsvg2-dev "${legacy_packages[@]}" \
    libasound2-dev libjack-jackd2-dev libpipewire-0.3-dev libspa-0.2-dev \
    libdrm-dev clang libclang-dev cmake ffmpeg libvulkan1 libegl1 libgl1 rpm

if [[ $system_only == true ]]; then
    exit 0
fi

export PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH"
if ! command -v rustup >/dev/null; then
    installer=$(mktemp)
    trap 'rm -f "$installer"' EXIT
    curl --proto '=https' --tlsv1.2 -fsSL https://sh.rustup.rs -o "$installer"
    sh "$installer" -y --no-modify-path --default-toolchain stable --profile minimal
fi

rustup toolchain install stable --profile minimal --component rustfmt --component clippy
bash "$(dirname -- "${BASH_SOURCE[0]}")/fetch-ffmpeg.sh"
bash "$(dirname -- "${BASH_SOURCE[0]}")/dev-linux.sh" --check-only
echo 'If Cargo is not yet on your PATH, source ~/.cargo/env (or $CARGO_HOME/env) and configure your shell PATH.'
