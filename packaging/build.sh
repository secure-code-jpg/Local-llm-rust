#!/bin/sh
# Requires staged sources plus installed runtime and SDK. No downloads.
set -eu
cd "$(dirname "$0")/.."
id=io.github.secure_code_jpg.LocalLlm
test -d vendor && test -f native/bindings.rs || { echo "Run packaging/prepare.sh first." >&2; exit 1; }
case "${1:-}" in
    '') rebuild=false ;;
    --rebuild) rebuild=true ;;
    *) echo "Usage: packaging/build.sh [--rebuild]" >&2; exit 1 ;;
esac
mkdir -p build dist
tmp=$(mktemp -d build/flatpak.XXXXXXXX)
trap 'rm -rf -- "$tmp"' EXIT
export LC_ALL=C.UTF-8 TZ=UTC
SOURCE_DATE_EPOCH=$(git log -1 --format=%ct)
export SOURCE_DATE_EPOCH
python3 packaging/notices.py
{
    git rev-parse HEAD
    flatpak --version
    flatpak-builder --version
    rustc --version
    for ref in org.freedesktop.Platform org.freedesktop.Sdk org.freedesktop.Sdk.Extension.rust-stable; do
        commit=$(flatpak info --user --show-commit "$ref//26.08")
        printf '%s %s\n' "$ref" "$commit"
    done
    sha256sum Cargo.lock native/bindings.rs native/THIRD-PARTY.txt packaging/native.sh "packaging/$id.yml"
} > "$tmp/LocalLlm.inputs"

build_candidate() {
    flatpak-builder --disable-download --disable-rofiles-fuse --repo="$tmp/repo" "$@" \
        "$tmp/app" "packaging/$id.yml"
    (
        cd "$tmp/app/files"
        find bin lib/searxng share/licenses/local-llm share/icons share/applications share/metainfo \
            -type f -print > ../../paths
        LC_ALL=C sort -o ../../paths ../../paths
        while IFS= read -r path; do sha256sum "$path"; done < ../../paths
    ) > "$tmp/LocalLlm.payload.sha256"
}
if "$rebuild"; then
    build_candidate --disable-cache
    mv "$tmp/LocalLlm.payload.sha256" "$tmp/first"
    mv "$tmp/app" "$tmp/first-app"
    build_candidate --disable-cache
    diff -u "$tmp/first" "$tmp/LocalLlm.payload.sha256"
    echo "B3 passed with matching clean payloads"
else
    build_candidate
fi
flatpak build-bundle "$tmp/repo" "$tmp/LocalLlm.flatpak" "$id"
(cd "$tmp" && sha256sum LocalLlm.flatpak LocalLlm.inputs LocalLlm.payload.sha256 > SHA256SUMS)
mv -t dist "$tmp/LocalLlm.flatpak" "$tmp/LocalLlm.inputs" "$tmp/LocalLlm.payload.sha256" "$tmp/SHA256SUMS"
(cd dist && sha256sum --check SHA256SUMS && cat SHA256SUMS)
