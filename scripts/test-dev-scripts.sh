#!/usr/bin/env bash
# Safe CLI smoke checks: no apt, SDK downloads, builds, or graphical sessions.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")"
for script in setup-linux.sh dev-linux.sh setup-linux-visual.sh visual-linux.sh \
    setup-windows-cross.sh windows-cross.sh dev-windows-wine.sh setup-windows-vm.sh package-linux.sh \
    fetch-cutout.sh fetch-ffmpeg.sh; do
    bash -n "$script"
    test -x "$script"
    "./$script" --help >/dev/null
    if [[ $script == dev-windows-wine.sh ]]; then continue; fi
    status=0
    "./$script" --not-a-valid-option >/dev/null 2>&1 || status=$?
    [[ $status == 2 ]] || { echo "$script: invalid option returned $status" >&2; exit 1; }
done
status=0
./dev-windows-wine.sh >/dev/null 2>&1 || status=$?
[[ $status == 2 ]]
# Both cross scripts must be able to read the current FFmpeg archive name.
name=$(sed -n "s/^\$name = '\([^']*\)'$/\1/p" fetch-ffmpeg.ps1)
[[ $name =~ ^ffmpeg-[a-zA-Z0-9._-]+-win64-lgpl-shared-[a-zA-Z0-9._-]+$ ]]
echo 'Development script CLI checks passed.'
