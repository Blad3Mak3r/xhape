#!/usr/bin/env bash
# Execute a prebuilt Windows application without requiring a successful cross-build.
set -euo pipefail
if [[ ${1:-} == --help || ${1:-} == -h ]]; then
    echo 'Usage: scripts/dev-windows-wine.sh /path/to/xhape-slint.exe [app arguments]'
    exit 0
fi
if (( $# == 0 )); then echo 'Provide a Windows executable (see --help).' >&2; exit 2; fi
if [[ $(uname -s) != Linux || $(uname -m) != x86_64 ]] || (( EUID == 0 )); then
    echo 'Run as a regular user on Linux x86_64.' >&2; exit 1
fi
if [[ ! -f $1 ]]; then echo "Executable not found: $1" >&2; exit 1; fi
if [[ -z ${DISPLAY:-} ]]; then echo 'Use scripts/visual-linux.sh x11 or an X11 session.' >&2; exit 1; fi
command -v wine >/dev/null || { echo 'Install Wine with setup-windows-cross.sh.' >&2; exit 1; }
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
export WINEPREFIX="${XHAPE_WINEPREFIX:-$root/src-tauri/target/xhape-wine}"
export WINEARCH=win64
mkdir -p -- "$(dirname -- "$WINEPREFIX")"
exe=$(realpath -- "$1"); shift
cd -- "$(dirname -- "$exe")"
exec wine "$exe" "$@"
