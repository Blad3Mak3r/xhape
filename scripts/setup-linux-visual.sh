#!/usr/bin/env bash
# Optional tools for real-window testing without a physical display.
set -euo pipefail
if [[ ${1:-} == --help ]]; then
    echo 'Usage: scripts/setup-linux-visual.sh (Debian/Ubuntu)'
    exit 0
fi
if (( $# != 0 )); then exit 2; fi
if [[ $(uname -s) != Linux ]] || ! command -v apt-get >/dev/null; then
    echo 'Debian/Ubuntu required.' >&2; exit 1
fi
root=()
if (( EUID != 0 )); then root=(sudo); fi
"${root[@]}" apt-get update
"${root[@]}" apt-get install -y --no-install-recommends \
    xvfb xauth xdotool x11-utils openbox weston dbus-daemon \
    imagemagick mesa-vulkan-drivers libgl1-mesa-dri vulkan-tools \
    fonts-dejavu-core sccache
echo 'Visual tools installed. Use scripts/visual-linux.sh x11 or wayland.'
