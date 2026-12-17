#!/bin/sh
# Run with the development toolchain after staging sources.
set -eu
cd "$(dirname "$0")/.."
desktop-file-validate packaging/*.desktop
appstreamcli validate --no-net packaging/*.metainfo.xml
export CARGO_NET_OFFLINE=true
cargo fmt --all -- --check
# The checked-in source replacement is confined to the offline build.
offline() {
    subcommand=$1
    shift
    cargo --config packaging/config.toml "$subcommand" --frozen "$@"
}
offline clippy --workspace --all-targets -- -D warnings
offline test --workspace
offline clippy -p supervisor --all-targets --features proof -- -D warnings
offline test -p supervisor --features proof
graph=$(offline tree --workspace --edges normal,build --prefix none --format '{p} {f}')
if printf '%s\n' "$graph" | grep -Eq '^(wgpu(-core)?|x11(-dl)?|x11rb|xkbcommon-dl-x11) |^(eframe|winit|glutin|glutin-winit|egui-winit) [^ ]+ (.*,)?(x11|glx)(,|$)'; then
    echo "Unexpected X11 or wgpu dependency" >&2
    exit 1
fi
