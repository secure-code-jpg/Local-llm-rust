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
dbus-run-session -- bash -euo pipefail <<'TEST'
flatpak run --user --unshare=network io.github.secure_code_jpg.LocalLlm &
app=$!
trap 'kill "$app" 2>/dev/null || true' EXIT
wait_title() {
    for n in {1..100}; do
        kill -0 "$app"
        if swaymsg -t get_tree -r | grep -F "Local LLM · $1" >/dev/null; then
            echo "Observed $1"
            return
        fi
        sleep 0.1
    done
    echo "Missing window state $1" >&2
    exit 1
}
wait_title Chat
wtype -M ctrl -k 2 -m ctrl
wait_title Models
wtype -M ctrl -k d -m ctrl
wait_title Downloading
wait_title Models
wtype -M ctrl -k 1 -m ctrl
wait_title Chat
wtype -d 40 'Hello'
wtype -k Return
wait_title Streaming
wait_title Ready
swaymsg workspace number 2 >/dev/null
sleep 123
swaymsg workspace number 1 >/dev/null
wait_title Unloaded
TEST
