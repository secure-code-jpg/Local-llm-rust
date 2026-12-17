#!/bin/sh
# Requires staged sources plus installed runtime and SDK. No downloads.
set -eu
cd "$(dirname "$0")/.."
id=io.github.secure_code_jpg.LocalLlm
test -d vendor || { echo "Run packaging/prepare.sh first." >&2; exit 1; }
mkdir -p build dist
tmp=$(mktemp -d build/flatpak.XXXXXXXX)
trap 'rm -rf -- "$tmp"' EXIT
flatpak-builder --disable-download --disable-rofiles-fuse --repo="$tmp/repo" \
    "$tmp/app" "packaging/$id.yml"
flatpak build-bundle "$tmp/repo" "$tmp/LocalLlm.flatpak" "$id"
mv -T -- "$tmp/LocalLlm.flatpak" dist/LocalLlm.flatpak
sha256sum dist/LocalLlm.flatpak
