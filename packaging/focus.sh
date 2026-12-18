#!/bin/bash
# Only use a dedicated headless compositor and disposable runner.
set -euo pipefail
: "${RUNNER_TEMP:?Requires a disposable runner}"
export XDG_RUNTIME_DIR
XDG_RUNTIME_DIR=$(mktemp -d "$RUNNER_TEMP/focus.XXXXXXXX")
unset WAYLAND_DISPLAY DISPLAY SWAYSOCK
printf 'output * resolution 1024x768\n' >"$XDG_RUNTIME_DIR/config"
WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1 \
    sway -c "$XDG_RUNTIME_DIR/config" >"$XDG_RUNTIME_DIR/sway.log" 2>&1 &
compositor=$!
trap 'kill "$compositor" 2>/dev/null || true' EXIT
for i in {1..100}; do
    bus=("$XDG_RUNTIME_DIR"/sway-ipc.*.sock)
    display=("$XDG_RUNTIME_DIR"/wayland-*)
    if test -S "${bus[0]}" && test -S "${display[0]}"; then break; fi
    sleep 0.1
done
test -S "${display[0]}"
test -S "${bus[0]}"
export SWAYSOCK="${bus[0]}"
export WAYLAND_DISPLAY="${display[0]##*/}"
dbus-run-session -- python3 packaging/focus.py
