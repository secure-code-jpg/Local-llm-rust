#!/bin/bash
# Optional host companion. The Flatpak payload never includes these libraries.
set -euo pipefail
cd "$(dirname "$0")/.."
test -f native/bindings.rs && test -f native/THIRD-PARTY.txt
mkdir -p build dist
tmp=$(mktemp -d build/npu.XXXXXXXX)
trap 'rm -rf -- "$tmp"' EXIT
# Official binary for exactly the same llama.cpp headers as prepare.sh.
curl -q -fsSL --proto '=https' --proto-redir '=https' --retry 3 -o "$tmp/runtime.tar.gz" \
    https://github.com/ggml-org/llama.cpp/releases/download/b13368/llama-b13368-bin-ubuntu-openvino-2026.5.1-x64.tar.gz
echo "c6387ba97d5df24db233e40fea4c584cf84bdff53f6f4208f18ae90a800e70a5  $tmp/runtime.tar.gz" | sha256sum --check
mkdir "$tmp/runtime" native/npu
tar -xzf "$tmp/runtime.tar.gz" --strip-components=1 -C "$tmp/runtime"
cp -a "$tmp/runtime"/{libllama.so*,libggml.so*,libggml-base.so*,libopenvino_c.so*} native/npu/
c++ -std=c++17 -O2 -fPIC -Inative/llama/include -Inative/llama/src -Inative/llama/ggml/include \
    -c crates/engine-sys/src/measure.cpp -o "$tmp/measure.o"
ar rcs native/npu/libmeasure_npu.a "$tmp/measure.o"
cargo --config packaging/config.toml build --frozen --release -p local-llm-npu
cargo --config packaging/config.toml build --frozen --release -p inference --features intel-npu --bin local-llm-npu-worker
dest="$tmp/local-llm-npu"
mkdir -p "$dest/engine"
cp -a "$tmp/runtime"/{libggml-openvino.so,libggml-cpu-haswell.so,libopenvino.so*,libopenvino_intel_npu*.so,libOpenCL.so*,libtbb.so*,openvino-licensing} \
    native/npu/*.so* target/release/local-llm-npu-worker "$dest/engine/"
cp -a target/release/local-llm-npu packaging/npu/* LICENSE native/THIRD-PARTY.txt docs/NPU.md "$dest/"
cp "$tmp/runtime/LICENSE" "$dest/LICENSE-llama.cpp"
for binary in "$dest"/engine/{local-llm-npu-worker,libggml-openvino.so,libggml-cpu-haswell.so,libopenvino_intel_npu*.so}; do
    LD_LIBRARY_PATH="$dest/engine" ldd "$binary" > "$tmp/linked"
    if grep 'not found' "$tmp/linked"; then exit 1; fi
done
if ldd "$dest/local-llm-npu" | grep -E 'llama|ggml|openvino'; then exit 1; fi
tar -C "$tmp" --sort=name --owner=0 --group=0 --numeric-owner --mtime="@$(git log -1 --format=%ct)" \
    -czf dist/LocalLlm-Intel-NPU.tar.gz local-llm-npu
(cd dist && sha256sum LocalLlm-Intel-NPU.tar.gz | tee -a SHA256SUMS)
