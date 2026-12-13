#!/usr/bin/env bash
# Experimental MSVC cross-builds and Wine execution. Native Windows CI remains authoritative.
set -euo pipefail
usage() {
    echo 'Usage: scripts/windows-cross.sh check|build|test|run [Cargo options]'
    echo 'Examples: scripts/windows-cross.sh build --release; scripts/windows-cross.sh test -p xhape-ui'
}
case "${1:-}" in
    -h|--help) usage; exit 0 ;;
    check|build|test|run) action=$1; shift ;;
    *) usage >&2; exit 2 ;;
esac
if [[ $(uname -s) != Linux || $(uname -m) != x86_64 ]] || (( EUID == 0 )); then
    echo 'Run as a regular user on Linux x86_64.' >&2; exit 1
fi
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
export PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH"
# Keep the SDK cached across private virtual desktops with temporary XDG caches.
export XWIN_CACHE_DIR="${XWIN_CACHE_DIR:-$root/src-tauri/target/xhape-windows-sdk/xwin-cache}"
mkdir -p "$XWIN_CACHE_DIR"
for tool in cargo cargo-xwin clang-cl lld-link cmake ninja; do
    command -v "$tool" >/dev/null || { echo "Missing $tool; run setup-windows-cross.sh." >&2; exit 1; }
done
name=$(sed -n "s/^\$name = '\([^']*\)'$/\1/p" "$root/scripts/fetch-ffmpeg.ps1")
if [[ ! $name =~ ^ffmpeg-[a-zA-Z0-9._-]+-win64-lgpl-shared-[a-zA-Z0-9._-]+$ ]]; then
    echo 'Cannot determine Windows FFmpeg SDK version.' >&2; exit 1
fi
export FFMPEG_DIR="$root/src-tauri/target/xhape-windows-sdk/$name"
if [[ ! -f $FFMPEG_DIR/lib/avutil.lib ]] || [[ ! -f $FFMPEG_DIR/include/libavutil/avutil.h ]] ||
    ! compgen -G "$FFMPEG_DIR/bin/avcodec-*.dll" >/dev/null; then
    echo 'Windows FFmpeg SDK missing; run setup-windows-cross.sh.' >&2; exit 1
fi
export XWIN_ARCH=x86_64
export CARGO_TARGET_DIR="$root/src-tauri/target/windows-cross"
if [[ $action == test || $action == run ]]; then
    command -v wine >/dev/null
    command -v winepath >/dev/null
    if [[ -z ${DISPLAY:-} ]]; then
        echo 'Wine needs X11; use scripts/visual-linux.sh x11 scripts/windows-cross.sh ...' >&2
        exit 1
    fi
    # Keep Wine settings separate from the desktop user's normal prefix.
    export WINEPREFIX="${XHAPE_WINEPREFIX:-$root/src-tauri/target/xhape-wine}"
    export WINEARCH=win64
    mkdir -p -- "$(dirname -- "$WINEPREFIX")"
    dll_path=$(winepath -w "$FFMPEG_DIR/bin")
    export WINEPATH="$dll_path${WINEPATH:+;$WINEPATH}"
    export CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUNNER=wine
fi
cd -- "$root/src-tauri"
args=()
case $action in
    check|build|run) args=(-p xhape-ui --bin xhape-slint) ;;
    test) args=(--workspace --exclude xhape-desktop) ;;
esac
# A package-specific test must not implicitly select the whole workspace.
if [[ $action == test ]]; then
    for arg in "$@"; do
        case "$arg" in -p|--package|--package=*|-p?*) args=(); break ;; --) break ;; esac
    done
fi
exec cargo +stable xwin "$action" --target x86_64-pc-windows-msvc "${args[@]}" "$@"
