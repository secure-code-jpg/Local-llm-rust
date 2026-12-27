#!/bin/sh
# Connected staging only. The Flatpak builder uses this snapshot offline.
set -eu
cd "$(dirname "$0")/.."

test -f Cargo.lock || { echo "Missing Cargo.lock. Resolve and review dependencies first." >&2; exit 1; }
test ! -e vendor || { echo "Move aside the previous vendor directory first." >&2; exit 1; }
test ! -e native || { echo "Move aside the previous native directory first." >&2; exit 1; }
tmp=$(mktemp -d .vendor.XXXXXXXX)
trap 'rm -rf -- "$tmp"' EXIT
cargo vendor --quiet --locked --versioned-dirs "$tmp/vendor" >/dev/null
mv -T -- "$tmp/vendor" vendor

# Use the same reviewed headers for host binding generation and SDK compilation.
mkdir "$tmp/llama"
curl --fail --location --proto '=https' --retry 3 -o "$tmp/llama.tar.gz" \
    https://codeload.github.com/ggml-org/llama.cpp/tar.gz/7b923e60af99239b876f33c192b736623ab573cf
echo "f9de435f3b356d0be32198a3db551c100dcf2f6a4c85afb9c0f69a986a422fc0  $tmp/llama.tar.gz" | sha256sum --check
tar -xf "$tmp/llama.tar.gz" --strip-components=1 -C "$tmp/llama"
python3 packaging/shaderc.py "$tmp"
mkdir native
python3 packaging/searxng.py
mv "$tmp/shaderc" native/shaderc
mv "$tmp/llama" native/llama
cargo --config packaging/config.toml run --frozen -p bindings
