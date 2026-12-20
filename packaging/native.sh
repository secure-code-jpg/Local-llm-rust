#!/bin/sh
# Keep the CPU registry independent of the Vulkan loader.
set -eu
cmake -S native/llama -B native/build -G Ninja \
    -DCMAKE_BUILD_TYPE=Release -DCMAKE_ARCHIVE_OUTPUT_DIRECTORY="$PWD/native/build/lib" \
    -DFETCHCONTENT_FULLY_DISCONNECTED=ON -DBUILD_SHARED_LIBS=OFF \
    -DLLAMA_BUILD_COMMON=OFF -DLLAMA_BUILD_EXAMPLES=OFF -DLLAMA_BUILD_TOOLS=OFF \
    -DLLAMA_BUILD_APP=OFF -DLLAMA_BUILD_TESTS=OFF -DLLAMA_BUILD_SERVER=OFF \
    -DLLAMA_OPENSSL=OFF -DLLAMA_SUBPROCESS=OFF -DLLAMA_USE_PREBUILT_UI=OFF \
    -DGGML_NATIVE=OFF -DGGML_BACKEND_DL=OFF -DGGML_RPC=OFF -DGGML_VULKAN=OFF \
    -DGGML_OPENMP=OFF -DGGML_CCACHE=OFF
cmake --build native/build --target ggml --parallel 3
cp native/build/lib/libggml.a native/build/lib/libggml-host.a
cmake -S native/llama -B native/build -DGGML_VULKAN=ON \
    -DGGML_VULKAN_SHADERC_SOURCE_DIR="$PWD/native/shaderc"
export CMAKE_BUILD_PARALLEL_LEVEL=3
cmake --build native/build --target llama
cp native/build/vk-shaderc/lib/Release/libshaderc_combined.a native/build/lib/
c++ -std=c++17 -O2 -fPIC -Inative/llama/include -Inative/llama/src -Inative/llama/ggml/include \
    -c crates/engine-sys/src/measure.cpp -o native/build/measure.o
ar rcs native/build/lib/libmeasure.a native/build/measure.o
