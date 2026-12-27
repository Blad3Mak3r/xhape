#!/usr/bin/env bash
# Downloads the FFmpeg build that Xhape links and ships on Linux into ffmpeg. The versions are those of
# fetch-ffmpeg.ps1, which does the same on Windows. It also builds
# libva in lib/libva, for the systems whose own is too old for FFmpeg (crates/xhape-video/src/libva.rs).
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

# FFmpeg opens libva at run time and ends the process when it lacks a function: Ubuntu 24.04 has 2.20, without the
# vaMapBuffer2 of 2.21. This one looks for the drivers where Debian, Fedora and the others keep them.
if [[ ! -f $target/lib/libva/libva-drm.so.2 ]]; then
    pkg-config --exists libdrm || { echo 'Missing libdrm-dev. Run bash scripts/setup-linux.sh first.' >&2; exit 1; }
    version=2.23.0
    build=$(mktemp -d)
    trap 'rm -rf -- "${temp:-}" "$build"' EXIT
    curl -fsSL --retry 3 -o "$build/libva.tar.bz2" \
        "https://github.com/intel/libva/releases/download/$version/libva-$version.tar.bz2"
    echo "9ac190a87017bfd49743248f5df7cf3b18a99a9962175caf6bbe3f1ea41b6dbb  $build/libva.tar.bz2" | sha256sum --check --quiet
    tar -xjf "$build/libva.tar.bz2" -C "$build"
    drivers=/usr/lib/x86_64-linux-gnu/dri:/usr/lib64/dri-nonfree:/usr/lib64/dri-freeworld:/usr/lib64/dri:/usr/lib/dri
    (
        cd -- "$build/libva-$version"
        ./configure --prefix=/usr --libdir=/usr/lib --with-drivers-path="$drivers" \
            --disable-x11 --disable-glx --disable-wayland --disable-static
        make -j"$(nproc)"
        make DESTDIR="$build/out" install-strip
    ) >"$build/log" 2>&1 || { tail -n 30 "$build/log" >&2; exit 1; }
    cp -- "$build/libva-$version/COPYING" "$target/LICENSE-libva.txt"
    mkdir -p "$target/lib/libva"
    cp -L -- "$build/out/usr/lib/libva.so.2" "$build/out/usr/lib/libva-drm.so.2" "$target/lib/libva/"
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
