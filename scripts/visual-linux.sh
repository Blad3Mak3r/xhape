#!/usr/bin/env bash
# Run a command (or interactive shell) in a private virtual X11/Wayland desktop.
set -euo pipefail
usage() {
    echo 'Usage: scripts/visual-linux.sh x11|wayland [command [args...]]'
    echo 'Without a command, opens a shell in the virtual desktop.'
}
case "${1:-}" in
    --help|-h) usage; exit 0 ;;
    x11|wayland) mode=$1; shift ;;
    *) usage >&2; exit 2 ;;
esac
if (( EUID == 0 )); then echo 'Run as a regular user.' >&2; exit 1; fi
for tool in xvfb-run dbus-run-session openbox xdotool import; do
    command -v "$tool" >/dev/null || { echo "Missing $tool; run setup-linux-visual.sh." >&2; exit 1; }
done
if [[ $mode == wayland ]]; then
    command -v weston >/dev/null || { echo 'Missing weston.' >&2; exit 1; }
fi
if (( $# == 0 )); then set -- bash --noprofile --norc -i; fi

# A private X server, D-Bus and runtime directory avoid touching the user's desktop.
runtime=$(mktemp -d)
trap 'rm -rf -- "$runtime"' EXIT
chmod 700 "$runtime"
export XDG_RUNTIME_DIR=$runtime
export XDG_CONFIG_HOME="$runtime/config" XDG_DATA_HOME="$runtime/data"
export XDG_CACHE_HOME="$runtime/cache" XDG_STATE_HOME="$runtime/state"
mkdir -p "$XDG_CONFIG_HOME" "$XDG_DATA_HOME" "$XDG_CACHE_HOME" "$XDG_STATE_HOME"
unset WAYLAND_DISPLAY WAYLAND_SOCKET DBUS_SESSION_BUS_ADDRESS
export LIBGL_ALWAYS_SOFTWARE=1
xvfb-run -a -s '-screen 0 1920x1080x24 -nolisten tcp' \
    dbus-run-session -- bash -c '
    set -euo pipefail
    mode=$1; shift
    export XDG_SESSION_TYPE=x11
    openbox >"$XDG_RUNTIME_DIR/openbox.log" 2>&1 &
    wm=$!
    compositor=
    cleanup() {
        if [[ -n $compositor ]]; then kill "$compositor" 2>/dev/null || true; wait "$compositor" 2>/dev/null || true; fi
        kill "$wm" 2>/dev/null || true; wait "$wm" 2>/dev/null || true
    }
    trap cleanup EXIT
    if [[ $mode == wayland ]]; then
        # Nest Weston in Xvfb so X11 tools can send input to, and capture, the compositor.
        # The app itself uses the Wayland socket rather than Xwayland.
        help=$(weston --help 2>&1 || true)
        renderer=(--use-pixman)
        if [[ $help == *--renderer* ]]; then renderer=(--renderer=pixman); fi
        weston --backend=x11-backend.so --socket=xhape-test --width=1600 --height=900 \
            --no-config --idle-time=0 "${renderer[@]}" --log="$XDG_RUNTIME_DIR/weston.log" &
        compositor=$!
        for ((i=0; i<100; i++)); do
            [[ -S $XDG_RUNTIME_DIR/xhape-test ]] && break
            kill -0 "$compositor" 2>/dev/null || break
            sleep 0.1
        done
        if [[ ! -S $XDG_RUNTIME_DIR/xhape-test ]]; then
            cat "$XDG_RUNTIME_DIR/weston.log" >&2
            exit 1
        fi
        export WAYLAND_DISPLAY=xhape-test XDG_SESSION_TYPE=wayland
    fi
    echo "Virtual desktop ready: DISPLAY=$DISPLAY WAYLAND_DISPLAY=${WAYLAND_DISPLAY:-none}"
    "$@"
' visual-linux "$mode" "$@"
