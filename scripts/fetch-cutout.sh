#!/usr/bin/env bash
# Downloads what cuts people out of a live input into cutout, for Linux: ONNX Runtime and its WebGPU
# provider. The versions and checksums are those of fetch-cutout.ps1, which does the same on Windows.
set -euo pipefail

usage() {
    echo 'Usage: bash scripts/fetch-cutout.sh'
}
case "${1:-}" in
    '') ;;
    -h|--help) usage; exit 0 ;;
    *) usage >&2; exit 2 ;;
esac

root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
target=$root/cutout
pin() { sed -n "s/^\$$1 = '\([^']*\)'$/\1/p" "$root/scripts/fetch-cutout.ps1"; }

temp=$(mktemp -d)
trap 'rm -rf -- "$temp"' EXIT
fetch() { # package/version sha256 library name-of-its-notices
    local id=${1%/*} version=${1#*/}
    curl -fsSL -o "$temp/$4.zip" "https://api.nuget.org/v3-flatcontainer/$id/$version/$id.$version.nupkg"
    echo "$2  $temp/$4.zip" | sha256sum --check --quiet
    unzip -p "$temp/$4.zip" LICENSE >"$target/LICENSE-$4.txt"
    unzip -p "$temp/$4.zip" ThirdPartyNotices.txt >"$target/ThirdPartyNotices-$4.txt"
    unzip -p "$temp/$4.zip" "runtimes/linux-x64/native/$3" >"$temp/$3"
    mv -- "$temp/$3" "$target/$3"
}

if [[ ! -f $target/libonnxruntime_providers_webgpu.so ]]; then
    mkdir -p "$target"
    fetch "$(pin runtime)" "$(pin runtimeSha256)" libonnxruntime.so onnxruntime
    fetch "$(pin provider)" "$(pin providerSha256)" libonnxruntime_providers_webgpu.so webgpu
fi
echo "The cut-out libraries are in $target."
