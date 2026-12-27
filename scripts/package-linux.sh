#!/usr/bin/env bash
# Build the native Linux packages (deb and AppImage with cargo-packager, rpm with cargo-generate-rpm) (K1 of plans/slint-migration.md).
set -euo pipefail

usage() {
    echo 'Usage: bash scripts/package-linux.sh [--formats deb,appimage,rpm]'
    echo 'Needs `cargo install cargo-packager cargo-generate-rpm --locked`. The packages land in target/packager/.'
}

formats=deb,appimage,rpm
while (($#)); do
    case "$1" in
        --formats) formats=${2:?--formats needs a value}; shift 2 ;;
        -h|--help) usage; exit 0 ;;
        *) usage >&2; exit 2 ;;
    esac
done

if [[ $(uname -s) != Linux ]]; then
    echo 'This script is for Linux.' >&2
    exit 1
fi
want_rpm=0
if [[ ,$formats, == *,rpm,* ]]; then
    want_rpm=1
    formats=$(sed -E 's/(^|,)rpm(,|$)/\1/; s/,$//' <<<"$formats")
    command -v cargo-generate-rpm >/dev/null || { echo 'Install cargo-generate-rpm first.' >&2; exit 1; }
    [[ -x /usr/lib/rpm/find-requires ]] || { echo 'Install the rpm package first.' >&2; exit 1; }
fi
if [[ -n $formats ]]; then
    command -v cargo-packager >/dev/null || { echo 'Install cargo-packager first.' >&2; exit 1; }
fi

# cargo-packager downloads the AppImage tools into this folder the first time and marks AppRun 0764,
# which the current appimagetool rejects, so they are fetched here with the mode it accepts.
if [[ $formats == *appimage* ]]; then
    tools=${XDG_CACHE_HOME:-$HOME/.cache}/.cargo-packager/AppImage
    mkdir -p "$tools"
    fetch() { # file url
        [[ -x $tools/$1 ]] || { curl -fsSL -o "$tools/$1" "$2" && chmod 755 "$tools/$1"; }
    }
    fetch AppRun-x86_64 https://github.com/tauri-apps/binary-releases/releases/download/apprun-old/AppRun-x86_64
    fetch linuxdeploy-x86_64.AppImage https://github.com/tauri-apps/binary-releases/releases/download/linuxdeploy/linuxdeploy-x86_64.AppImage
    fetch linuxdeploy-plugin-appimage.AppImage https://github.com/linuxdeploy/linuxdeploy-plugin-appimage/releases/download/continuous/linuxdeploy-plugin-appimage-x86_64.AppImage
fi

root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
"$root/scripts/fetch-cutout.sh"
"$root/scripts/fetch-ffmpeg.sh"
export FFMPEG_DIR=$root/ffmpeg
# linuxdeploy looks for the libraries of the AppImage there.
export LD_LIBRARY_PATH=$FFMPEG_DIR/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}
if [[ -n $formats ]]; then
    cd -- "$root/crates/xhape-ui"
    # NO_STRIP: linuxdeploy's bundled strip cannot read the binaries of a current toolchain.
    # APPIMAGE_EXTRACT_AND_RUN: the tools are AppImages themselves and a build machine often has no FUSE.
    NO_STRIP=true APPIMAGE_EXTRACT_AND_RUN=1 cargo packager --release --formats "$formats" --config Packager.toml
fi
if ((want_rpm)); then
    # cargo-generate-rpm packs the release binary, so build it first (cargo-packager does that itself).
    cd -- "$root"
    cargo build --release -p xhape-ui --bin xhape
    mkdir -p target/packager
    cargo generate-rpm -p crates/xhape-ui --auto-req "$root/crates/xhape-ui/packaging/rpm-requires.sh" -o target/packager/
fi
