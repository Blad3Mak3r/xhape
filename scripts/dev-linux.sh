#!/usr/bin/env bash
# Run the native Slint app on Linux from any working directory.
set -euo pipefail

usage() {
    echo 'Usage: bash scripts/dev-linux.sh [--debug|--release] [--check-only]'
    echo 'Release is the default. Check-only does not build or launch Xhape.'
}

configuration=release
check_only=false
for arg in "$@"; do
    case "$arg" in
        --debug) configuration=debug ;;
        --release) configuration=release ;;
        --check-only) check_only=true ;;
        -h|--help) usage; exit 0 ;;
        *) usage >&2; exit 2 ;;
    esac
done

if [[ $(uname -s) != Linux ]]; then
    echo 'This script is for Linux.' >&2
    exit 1
fi
if (( EUID == 0 )); then
    echo 'Run the development launcher as your regular user, not root.' >&2
    exit 1
fi

export PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH"
for tool in rustup cargo cc c++ cmake clang pkg-config; do
    if ! command -v "$tool" >/dev/null; then
        echo "Missing $tool. Run bash scripts/setup-linux.sh first." >&2
        exit 1
    fi
done

cargo +stable --version
rustup run stable rustc --version
if ! pkg-config --print-errors --exists \
    alsa jack libpipewire-0.3 libspa-0.2 dbus-1 gtk+-3.0 xkbcommon xkbcommon-x11 wayland-client \
    librsvg-2.0 openssl; then
    echo 'Missing development libraries. Run bash scripts/setup-linux.sh first.' >&2
    exit 1
fi
# Bindgen needs the shared libclang, not just the clang executable.
if [[ -n ${LIBCLANG_PATH:-} ]]; then
    if [[ ! -f $LIBCLANG_PATH ]] &&
        ! compgen -G "$LIBCLANG_PATH/libclang.so*" >/dev/null &&
        ! compgen -G "$LIBCLANG_PATH/libclang-[0-9]*.so*" >/dev/null; then
        echo 'LIBCLANG_PATH does not contain libclang.' >&2
        exit 1
    fi
elif ! /sbin/ldconfig -p | grep -E 'libclang(-[0-9]+)?\.so' >/dev/null; then
    echo 'libclang not found. Install libclang-dev or set LIBCLANG_PATH.' >&2
    exit 1
fi

echo "Desktop session: ${XDG_SESSION_TYPE:-unknown}"
if [[ $check_only == true ]]; then
    echo 'Linux development prerequisites are ready.'
    exit 0
fi

# Do not force X11, Wayland, a GPU backend or a display; respect the current session.
if [[ -z ${DISPLAY:-} && -z ${WAYLAND_DISPLAY:-} && -z ${WAYLAND_SOCKET:-} ]]; then
    echo 'No graphical session found. Use --check-only or run Cargo checks from SSH.' >&2
    exit 1
fi

cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
# Use the repository's FFmpeg build, not the system's or a stale FFMPEG_DIR.
scripts/fetch-ffmpeg.sh >/dev/null
export FFMPEG_DIR=$PWD/ffmpeg
export LD_LIBRARY_PATH=$FFMPEG_DIR/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}
# What cuts people out of a live input; without it (scripts/fetch-cutout.sh) the input shows whole.
export XHAPE_CUTOUT_DIR="${XHAPE_CUTOUT_DIR:-$PWD/cutout}"
cargo_args=(+stable run -p xhape-ui --bin xhape)
if [[ $configuration == release ]]; then
    cargo_args+=(--release)
fi
exec cargo "${cargo_args[@]}"
