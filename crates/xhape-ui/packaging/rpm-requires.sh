#!/usr/bin/env bash
# What the rpm needs of the system, for `cargo generate-rpm --auto-req`: what rpm finds in the files
# listed on stdin, without the FFmpeg libraries that the package itself carries.
set -euo pipefail
/usr/lib/rpm/find-requires | grep -Ev '^lib(av[a-z]+|sw[a-z]+)\.so'
