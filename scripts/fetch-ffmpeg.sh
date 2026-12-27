#!/usr/bin/env bash
# Downloads the FFmpeg build that Xhape links and ships on Linux into ffmpeg. The versions are those of
# fetch-ffmpeg.ps1, which does the same on Windows.
set -euo pipefail

usage() {
    echo 'Usage: bash scripts/fetch-ffmpeg.sh'
}
case "${1:-}" in
    '') ;;
    -h|--help) usage; exit 0 ;;
    *) usage >&2; exit 2 ;;
esac

root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
target=$root/ffmpeg
pin() { sed -n "s/^\$$1 = '\([^']*\)'$/\1/p" "$root/scripts/fetch-ffmpeg.ps1" | sed 's/win64/linux64/'; }
# avcodec-63.dll is libavcodec.so.63 here: a folder left by another version is downloaded again.
library=$(pin library | sed 's/^\(.*\)-\([0-9]*\)\.dll$/lib\1.so.\2/')

if [[ ! -f $target/lib/$library || ! -f $target/include/libavutil/avutil.h ]]; then
    temp=$(mktemp -d)
    trap 'rm -rf -- "$temp"' EXIT
    releases=https://github.com/BtbN/FFmpeg-Builds/releases/download
    if ! curl -fsSL --retry 3 -o "$temp/ffmpeg.tar.xz" "$releases/latest/$(pin name).tar.xz"; then
        echo "The latest FFmpeg build cannot be downloaded. Using $(pin pinned)."
        curl -fsSL --retry 3 -o "$temp/ffmpeg.tar.xz" "$releases/$(pin pinned).tar.xz"
    fi
    mkdir "$temp/ffmpeg"
    tar -xJf "$temp/ffmpeg.tar.xz" -C "$temp/ffmpeg" --strip-components=1
    if [[ -d $target ]]; then
        rm -rf -- "$target"
        # Cargo only looks at the path of the folder, and would keep the bindings of the other version.
        if [[ -z ${GITHUB_ENV:-} ]]; then
            for cargo_profile in dev release optimized; do
                cargo clean --manifest-path "$root/Cargo.toml" -p ffmpeg-sys-next --profile "$cargo_profile"
            done
        fi
    fi
    mv -- "$temp/ffmpeg" "$target"
fi

if [[ -n ${GITHUB_ENV:-} ]]; then
    libraries=("$target"/lib/libavcodec.so.??)
    {
        echo "FFMPEG_DIR=$target"
        # The tests and the packagers load the libraries from there.
        echo "LD_LIBRARY_PATH=$target/lib"
        # Part of the key of the Rust caches, whose bindings are those of one version.
        echo "FFMPEG_CACHE_KEY=${libraries[0]##*/}"
    } >>"$GITHUB_ENV"
else
    echo "FFmpeg is in $target. Before building, set:"
    echo "  export FFMPEG_DIR='$target' LD_LIBRARY_PATH='$target/lib'"
fi
