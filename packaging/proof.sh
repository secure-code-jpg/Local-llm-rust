#!/bin/sh
# Test-only application ID. Run only in a disposable test account.
set -eu
id=io.github.secure_code_jpg.LocalLlm.Proof
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
flatpak build-init "$tmp/app" "$id" org.freedesktop.Sdk org.freedesktop.Platform 26.08
install -Dm755 "$1" "$tmp/app/files/bin/supervisor"
cargo --config packaging/config.toml build --frozen -p transfer
install -Dm755 target/debug/transfer "$tmp/app/files/bin/check-search"
for name in ui cpu gpu transfer; do
    ln "$tmp/app/files/bin/supervisor" "$tmp/app/files/bin/check-$name"
done
flatpak build-finish --command=supervisor --socket=wayland --device=dri --share=network "$tmp/app"
flatpak build-export "$tmp/repo" "$tmp/app" >/dev/null
flatpak build-bundle "$tmp/repo" "$tmp/test.flatpak" "$id"
flatpak install --user --noninteractive --bundle "$tmp/test.flatpak"
python3 packaging/proof.py
