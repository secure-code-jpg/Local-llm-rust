#!/bin/sh
# Connected staging only. The Flatpak builder uses this snapshot offline.
set -eu
cd "$(dirname "$0")/.."

test -f Cargo.lock || { echo "Missing Cargo.lock. Resolve and review dependencies first." >&2; exit 1; }
test ! -e vendor || { echo "Move aside the previous vendor directory first." >&2; exit 1; }
tmp=$(mktemp -d .vendor.XXXXXXXX)
trap 'rm -rf -- "$tmp"' EXIT
cargo vendor --quiet --locked --versioned-dirs "$tmp/vendor" >/dev/null
mv -T -- "$tmp/vendor" vendor
