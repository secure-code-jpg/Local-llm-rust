# Build and packaging specification

The repository starts with a plan. The commands below are targets for the implementation agent. Keep generated artifacts and model weights outside Git.

## Version baseline

Checked 2026-12-17. Before locking, check stable releases, compatibility, security notices, MSRV and licenses again. Record the exact versions used and any justified exception. The installed runtime and host Flatpak update independently. Never resolve moving branches during a build or app launch.

| Component | Reviewed baseline | Purpose |
| --- | --- | --- |
| [Rust](https://blog.rust-lang.org/releases/) | 1.100.1, edition 2024 | Stable compiler, Cargo, fmt and Clippy |
| [Freedesktop SDK](https://flathub.org/en/apps/org.freedesktop.Sdk) | 26.08 branch, 26.08.6 observed | Platform, SDK and matching rust-stable extension |
| [Flatpak](https://github.com/flatpak/flatpak/releases/tag/1.18.6) | 1.18.6 reference host | Verify actual portal support on every target |
| [eframe](https://docs.rs/crate/eframe/0.38.1/features) / [egui](https://docs.rs/crate/egui/0.38.1) | 0.38.1 | Use eframe's egui re-export |
| [llama.cpp](https://github.com/ggml-org/llama.cpp/releases/tag/v1.2.0) | v1.2.0 · `7b923e60af99239b876f33c192b736623ab573cf` | Native CPU and Vulkan library |
| [bindgen](https://docs.rs/crate/bindgen/0.73.2) | 0.73.2 | Build-only bindings to a small allowlist |
| [ureq](https://docs.rs/crate/ureq/3.6.0/features) | 3.6.0 | Blocking HTTP with rustls in the transfer binary |
| [sha2](https://docs.rs/crate/sha2/0.11.3) | 0.11.3 | Streaming integrity checks |
| [serde](https://docs.rs/crate/serde/1.0.230) / [serde_json](https://docs.rs/crate/serde_json/1.0.157) | 1.0.230 / 1.0.157 | Typed protocol, catalog and local state |
| [gio](https://docs.rs/crate/gio/0.22.11) | 0.22.11 | Supervisor only, existing GLib D-Bus and Unix FD passing |
| [libseccomp Rust](https://docs.rs/crate/libseccomp/0.4.0) / [native](https://github.com/seccomp/libseccomp/releases/tag/v2.6.2) | 0.4.0 / 2.6.2 | Install and synchronize process restrictions |
| [rustix](https://docs.rs/crate/rustix/1.1.6) | 1.1.6 | Narrow, safe Linux file and timer operations when std is insufficient |
| [url](https://docs.rs/crate/url/2.5.9) | 2.5.9 | Canonical endpoint and form handling in trusted network policy code |

Prefer the smallest feature set. No async service runtime, browser, GPU monitoring daemon, Python inference stack or separate model server. GIO is used for the sandbox portal, with no GTK UI. Verify native libraries in the selected runtime. Include missing ones as pinned Flatpak modules. Keep helper-specific dependencies out of other binaries. Use the native library directly so the reviewed release and headers agree.

## App manifest target

Proposed application ID `io.github.secure_code_jpg.LocalLlm`. Keep it consistent across desktop metadata, resources, permissions and tests. This excerpt specifies the complete set of runtime grants, not a buildable manifest.

```yaml
app-id: io.github.secure_code_jpg.LocalLlm
runtime: org.freedesktop.Platform
runtime-version: '26.08'
sdk: org.freedesktop.Sdk
sdk-extensions:
  - org.freedesktop.Sdk.Extension.rust-stable
command: local-llm
finish-args:
  - --socket=wayland
  - --device=dri
  - --share=network
```

No X11 fallback, shared IPC, audio, home/host paths, broad D-Bus grants, background permission, host execution or privileged build shortcuts. The filtered [Flatpak portal](https://github.com/flatpak/flatpak/blob/1.18.6/data/org.freedesktop.portal.Flatpak.xml) differs from the privileged host service. Never request access to the latter. Check the final exported metadata as well as the manifest.

## Build sequence

1. In a connected preparation environment, verify SDK/extension availability and pin toolchain identifiers, source hashes, runtime commits and the Cargo dependency graph. Commit Cargo.lock and an offline source manifest. Generate vendored staging files outside Git. Verify all sources before executing build scripts. Keep this separate from runtime network policy.
2. Set eframe `default-features = false` with only `wayland`, `glow` and `default_fonts` initially. Review `cargo tree -e features` for indirect feature re-enablement. Use Wayland/EGL for the window and OpenGL for rendering. Keep Vulkan compute in the worker. Verify the [runtime Mesa extension](https://docs.flatpak.org/en/latest/extension.html) supplies the Vulkan driver. Never bundle host driver files.
3. Stage CMake, a C++ compiler, Vulkan headers/loader, libclang for bindgen and build-time Python where required. Add a matching build-only LLVM extension if needed. Follow [the release build guide](https://github.com/ggml-org/llama.cpp/blob/v1.2.0/docs/build.md) and [pinned shader sources](https://github.com/ggml-org/llama.cpp/blob/v1.2.0/ggml/src/ggml-vulkan/cmake/shaderc/sources.json). Stage Shaderc v2026.4 and its matching glslang, SPIRV-Tools and SPIRV-Headers locally in the expected third_party layout. Set `GGML_VULKAN_SHADERC_SOURCE_DIR`. Disable CMake network fetching. Do not run a dependency sync inside the builder.
4. Build the llama library with `GGML_VULKAN=ON`, portable CPU settings and `GGML_NATIVE=OFF`. Build only required targets. Disable optional network, tools, server, tests, examples, dynamic plugin discovery and unrelated accelerator backends using supported release options. Check the CMake cache and unused-option warnings. Package the required native libraries and notices. No host CPU-specific instructions outside runtime-dispatched paths.
5. Generate the matching bindings, build Rust with locked offline inputs, verify native linkage inside the installed runtime and test real portal children. Preserve symbols separately for local debugging. No downloaded models, compiler, headers, test helpers or private configuration in release output.

## Reproduction targets

Create `packaging/io.github.secure_code_jpg.LocalLlm.yml` and a source preparation script during implementation. From the repository root, once all sources, runtimes and SDK extensions have been staged, target the following workflow.

```sh
mkdir -p build
flatpak-builder --disable-download --repo=repo build/app packaging/io.github.secure_code_jpg.LocalLlm.yml
mkdir -p dist
flatpak build-bundle repo dist/LocalLlm.flatpak io.github.secure_code_jpg.LocalLlm
flatpak install --user --bundle dist/LocalLlm.flatpak
flatpak info --show-permissions io.github.secure_code_jpg.LocalLlm
flatpak run --unshare=network io.github.secure_code_jpg.LocalLlm
```

Use a fresh empty build directory per build. Keep the builder network disabled. Never grant the build sandbox the runtime network permission. Repeat in a clean environment and compare normalized artifacts, dependency identities and checksums. Document any remaining nondeterminism before claiming bit-for-bit reproducibility.
