#!/usr/bin/env bash
# Optional Windows x64 cross toolchain and Wine on Debian/Ubuntu x86_64.
set -euo pipefail
usage() {
    echo 'Usage: scripts/setup-windows-cross.sh [--cache-sdk]'
    echo 'Review Microsoft SDK terms before --cache-sdk: https://go.microsoft.com/fwlink/?LinkId=2086102'
}
cache=false
case "${1:-}" in
    '') ;;
    --cache-sdk) cache=true ;;
    --help|-h) usage; exit 0 ;;
    *) usage >&2; exit 2 ;;
esac
if (( $# > 1 )); then usage >&2; exit 2; fi
if [[ $(uname -s) != Linux || $(uname -m) != x86_64 ]] || ! command -v apt-get >/dev/null; then
    echo 'Debian/Ubuntu x86_64 required.' >&2; exit 1
fi
if (( EUID == 0 )); then echo 'Run as a regular user.' >&2; exit 1; fi
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
export PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH"
# Keep the SDK cached across private virtual desktops with temporary XDG caches.
export XWIN_CACHE_DIR="${XWIN_CACHE_DIR:-$root/target/xhape-windows-sdk/xwin-cache}"
mkdir -p "$XWIN_CACHE_DIR"
command -v rustup >/dev/null || { echo 'Run scripts/setup-linux.sh first.' >&2; exit 1; }
sudo apt-get update
sudo apt-get install -y --no-install-recommends \
    clang llvm lld libclang-dev cmake ninja-build unzip curl wine wine64
rustup target add --toolchain stable x86_64-pc-windows-msvc
cargo +stable install --locked --version 0.24.2 cargo-xwin
if [[ $cache == true ]]; then
    XWIN_ARCH=x86_64 cargo +stable xwin cache xwin
fi
# Reuse the version from the native Windows SDK fetcher, but keep this SDK separate.
name=$(sed -n "s/^\$name = '\([^']*\)'$/\1/p" "$root/scripts/fetch-ffmpeg.ps1")
pinned=$(sed -n "s/^\$pinned = '\([^']*\)'$/\1/p" "$root/scripts/fetch-ffmpeg.ps1")
if [[ ! $name =~ ^ffmpeg-[a-zA-Z0-9._-]+-win64-lgpl-shared-[a-zA-Z0-9._-]+$ ]]; then
    echo 'Cannot determine Windows FFmpeg SDK version.' >&2; exit 1
fi
sdk_root="$root/target/xhape-windows-sdk"
sdk="$sdk_root/$name"
mkdir -p "$sdk_root"
if [[ ! -d $sdk ]]; then
    temp=$(mktemp -d "$sdk_root/.download.XXXXXX")
    trap 'rm -rf -- "$temp"' EXIT
    releases=https://github.com/BtbN/FFmpeg-Builds/releases/download
    folder=$name
    if ! curl --proto '=https' --tlsv1.2 -fSL --retry 3 "$releases/latest/$name.zip" -o "$temp/sdk.zip"; then
        folder=${pinned##*/}
        curl --proto '=https' --tlsv1.2 -fSL --retry 3 "$releases/$pinned.zip" -o "$temp/sdk.zip"
    fi
    unzip -q "$temp/sdk.zip" -d "$temp"
    test -f "$temp/$folder/include/libavutil/avutil.h"
    test -f "$temp/$folder/lib/avutil.lib"
    compgen -G "$temp/$folder/bin/avcodec-*.dll" >/dev/null
    mv -T -- "$temp/$folder" "$sdk"
fi
test -f "$sdk/include/libavutil/avutil.h"
test -f "$sdk/lib/avutil.lib"
compgen -G "$sdk/bin/avcodec-*.dll" >/dev/null
echo "Windows FFmpeg SDK: $sdk"
echo 'Cross toolchain installed. Review SDK terms before the first cargo-xwin build.'
echo 'Use scripts/windows-cross.sh check|build|test|run. Cross-build support is experimental.'
