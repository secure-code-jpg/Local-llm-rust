# Build and packaging specification

The preview runs its UI as an offline child of a restricted supervisor. Only the disposable transfer binary links the HTTP client. Only the CPU and Vulkan workers link the native engine. Keep generated artifacts and model weights outside Git.

## Version baseline

Checked 2026-12-17. Recheck version compatibility, advisories and licenses before updating pins. The installed runtime and host Flatpak update independently. Never resolve moving branches during a build or app launch.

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

## Bundled search dependencies

The transfer worker embeds the runtime's CPython 3.14 with [PyO3 0.30.1](https://crates.io/crates/pyo3/0.30.1) (MIT or Apache-2.0, default features off). Install Python development libraries for host testing. Use `PYO3_PYTHON=/usr/bin/python3` on a matching Python 3.14 host for the installed proof.

[Connected staging](../packaging/searxng.py) verifies the archive of [SearXNG 34c1913](https://github.com/searxng/searxng/tree/34c191342322802232b0769e07c3bf5c48e22a93) (AGPL-3.0-or-later) and the [pinned x86-64 wheels](../packaging/searxng-wheels.lock). It keeps the Bing and Mwmbl engines, normalization, result ranking and their imports. The staging script removes the CLI and replaces the network layer with a refusal. Python modules, the local adapter, source pins and wheel license notices live under `/app/lib/searxng`. The app uses Rust for the transport, approval and final output checks. No Python packages are downloaded at launch.

## Build the preview

Use Flatpak 1.18.6 with spawn portal v8 and a working filtered session bus. Older portals are refused. In particular, 1.14.6 clears the launcher's environment before resolving the Wayland socket, even when the child has the display grant. CI builds the SHA-256-checked reference Flatpak under the runner's temporary directory. This is a host test prerequisite and adds no component to the app.

Use a clean Linux checkout with Git, rustup, pkg-config, Wayland and xkbcommon development files, Flatpak, flatpak-builder, desktop-file-utils, elfutils, GLib and libseccomp development files, the SVG loader (librsvg2-common on Ubuntu), AppStream and Python 3.14 with development headers. The [workflow](../.github/workflows/flatpak.yml) lists the Ubuntu packages. CI uses Weston for an isolated headless Wayland session.

### Connected preparation

Use a trusted Flathub remote. Install the 26.08 runtime, SDK and Rust extension in the same user installation. Record the active commits when comparing builds.

```sh
flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
flatpak install --user flathub org.freedesktop.Platform//26.08 org.freedesktop.Sdk//26.08 org.freedesktop.Sdk.Extension.rust-stable//26.08
flatpak list --user --runtime --columns=ref,active
rustup show active-toolchain
packaging/prepare.sh
```

The development toolchain is pinned in [rust-toolchain.toml](../rust-toolchain.toml). The SDK supplies its own Rust compiler and prints its version during the build. [Cargo.lock](../Cargo.lock) pins registry versions and checksums. Preparation uses `cargo vendor --locked` to stage the source tree in `vendor/`. When updating the lock, move the old staging directory aside and prepare again. Keep staged sources out of Git.

### Offline build and launch

Run from the repository root. Use a fresh test profile with the runtime already installed.

```sh
packaging/check.sh
packaging/build.sh
(cd dist && sha256sum --check SHA256SUMS)
flatpak install --user --bundle dist/LocalLlm.flatpak
flatpak info --user --show-permissions io.github.secure_code_jpg.LocalLlm
flatpak run --user --unshare=network io.github.secure_code_jpg.LocalLlm
```

[The manifest](../packaging/io.github.secure_code_jpg.LocalLlm.yml) uses only local sources. The builder disables downloads and the build sandbox has no network grant. Cargo uses the staged source configuration and `--frozen`. The script records checksums under `dist/`. Use the same user installation for all three runtime refs. Runtime and SDK branch updates can change output.

After closing the app, run `python3 packaging/verify.py` in a disposable Wayland session. It checks the installed metadata, requires a clear failure without Wayland even with DISPLAY set, and observes a surface commit under the expected app ID with network disabled. It terminates its own preview. See [test coverage](TESTING.md).

## Reproduce the candidate

Start from a clean checkout of the exact source revision. Use the same host tools, SDK, platform and Rust extension commits as the original builder. The CPU worker requires AVX2, BMI2, FMA and F16C. The supervisor checks for Flatpak spawn portal v8 or higher with Unix FD passing. Flatpak 1.18.6 is the tested reference. Earlier releases may fail even when the version probe passes. X11 is unsupported.

Run `packaging/build.sh --rebuild` after preparation to compile twice in fresh build directories with builder cache lookups disabled. Both builds use the same staged sources. A mismatch in any packaged binary, desktop asset or license file stops the build and identifies the differing file. Compare the same outputs between builders using the following files.

| File under `dist/` | Purpose |
| --- | --- |
| `LocalLlm.flatpak` | Unsigned local candidate. Do not publish before Step 14. |
| `SHA256SUMS` | Integrity check for the bundle and both reports. A checksum supplied with a file cannot authenticate its origin. |
| `LocalLlm.inputs` | Git revision, tool versions, runtime commits and hashes of the lockfile, bindings, notices and build recipes. |
| `LocalLlm.payload.sha256` | Sorted SHA-256 values for the five executables, desktop assets and license files. Compare this list separately from the outer bundle. |

If the payload differs, compare inputs first, then inspect the affected files, ELF dependencies, build IDs and native compile flags. Bundle timestamps and OSTree metadata can vary even when the payload matches. Matching payloads alone do not prove bit-identical bundles. Keep raw diagnostics local. The [installed checks](TESTING.md#candidate-checks) compare the installed files to the build report.

Find the source revision, Linux Cargo inventory, registry checksums and upstream notices in `/app/share/licenses/local-llm/THIRD-PARTY.txt` inside the installation. The same directory contains the project license and native notices. The pinned shader source manifest is in the reviewed llama.cpp tree. Preserve corresponding sources, build instructions and applicable notices for any future distribution. No upload or signing occurs here.

## Upgrade and removal

Quit the application before changing an installation. For a newer locally built bundle with the same app ID, repeat the checksum and install commands above. Keep the previous bundle until the new version starts offline. A normal uninstall retains the app profile, including models. Remove an individual model through **Models → Delete file** after unloading it.

```sh
flatpak uninstall --user io.github.secure_code_jpg.LocalLlm
```

To remove **all** app data including downloaded models, use `flatpak uninstall --user --delete-data io.github.secure_code_jpg.LocalLlm` instead. This deletes the Flatpak profile and resets its permissions. It cannot erase external copies or backups.

## Dependency and permission scope

The UI uses eframe 0.38.1 (MIT OR Apache-2.0), which supplies the window, egui and OpenGL rendering. Its only enabled features are `wayland`, `glow` and `default_fonts`. The UI pins the same egui-winit 0.38.1 (MIT OR Apache-2.0) as eframe to enable just its `smithay-clipboard` feature. Cargo combines the two feature sets. This gives egui native text transfers through the existing Wayland connection using smithay-clipboard 0.7.3 (MIT). The full `clipboard` feature would also enable arboard and X11.

The check script rejects X11 and wgpu in the active Linux dependency tree. Cargo also locks packages for inactive features and other targets.

The supervisor uses gio 0.22.11 (MIT) for the filtered D-Bus connection and Unix file descriptors. The shared Linux adapter uses libseccomp 0.4.0 (Apache-2.0 OR MIT) and libc 0.2.191 (Apache-2.0 OR MIT) for filters, descriptor checks and syscall probes. The 26.08 SDK includes GLib 2.88.3 and libseccomp 2.6.2. There is no daemon or inference library.

The app ID is `io.github.secure_code_jpg.LocalLlm`. The complete runtime grants are `--socket=wayland`, `--device=dri` and `--share=network`. The release build installs the supervisor, UI, `local-llm-cpu`, `local-llm-vulkan` and `local-llm-transfer`. The `proof` feature is reserved for a [disposable test installation](TESTING.md#installed-isolation-checks). Never include it in a distributed build.

The supervisor uses the storage library for private files. The helper reads only its compiled catalog. It uses the versions above of serde (derive) and serde_json for strict catalog and state records, sha2 without default features for streaming SHA-256, and rustix (std, fs, process, rand) for Linux directory-relative operations, owner checks, read-only mount checks and OS-generated chat IDs. All offer MIT or Apache-2.0. Tests alone use tempfile 3.27.0 (MIT or Apache-2.0, default features off) for disposable roots. The Flatpak build stages the catalog, including the small pointer fixtures.

The separate core library uses serde 1.0.230 with derive and serde_json 1.0.157 (both MIT OR Apache-2.0) for bounded typed frames. The new transitive pins are itoa 1.0.19 (MIT OR Apache-2.0) and zmij 1.0.23 (MIT). The Flatpak stages the crate so Cargo can resolve the workspace offline. The UI calls the core state machine directly for inference. The supervisor owns a separate core state machine for actual transfers. Dedicated reader and writer threads use bounded channels to keep pipe I/O off the UI thread.

The transfer binary uses ureq 3.6.0 with only the rustls feature and url 2.5.9 for canonical HTTPS destinations (both MIT OR Apache-2.0). Core also uses the existing url pin so the UI, supervisor and helper validate the same canonical destination. Transfer uses the existing serde pins with serde_json’s `raw_value` feature to borrow individual JSON hits without building a full result tree. The pinned ureq resolver API supplies checked socket addresses to the default connector. TLS uses rustls, AWS-LC and WebPKI roots. There is no cookie jar, decompressor or proxy configuration. The SDK needs a C compiler for the TLS provider. Re-run destination and header checks when changing HTTP dependencies.

## Step 01 build inputs

The [verified x86_64 build](https://github.com/secure-code-jpg/Local-llm-rust/actions/runs/50129920138) used Rust 1.100.1 in the SDK. Its Freedesktop 26.08 commits are recorded below. Compare these with `flatpak info --user --show-commit NAME//26.08` before reproducing this build. Normal staging follows signed 26.08 updates.

```text
org.freedesktop.Platform 55c0997eecae4eeeb6701b6f95c830388eee17280bb4d9e48f5e50368200188b
org.freedesktop.Sdk 70c90e913d4355dc4295e354e5ea9e163317782fbbf9795ece52f96079637dce
org.freedesktop.Sdk.Extension.rust-stable 93b293587a9f7bb490c6ed51e8b2647a99e2065587ee368d99d53bb1f5560d72
```

CI prints the declared licenses in the Linux Cargo graph. The candidate includes the embedded font notices, including OFL-1.1 and Ubuntu-font-1.0 terms. The preview is a development build.

## Native workers

Connected preparation uses Python 3.12 or newer, curl, tar, sha256sum and libclang development headers. It verifies the pinned MIT-licensed llama.cpp archive, then runs host-only bindgen 0.73.2 (BSD-3-Clause, runtime loading only) against the staged headers. Move both `vendor/` and `native/` aside before refreshing. Never commit either directory.

The [verified source manifest](https://github.com/ggml-org/llama.cpp/blob/v1.2.0/ggml/src/ggml-vulkan/cmake/shaderc/sources.json) pins Shaderc v2026.4 and its glslang, SPIRV-Tools and SPIRV-Headers revisions. Preparation verifies each SHA-256 before extraction. Vulkan uses the embedded shader compiler at runtime. Shaderc and SPIRV-Tools use Apache-2.0, SPIRV-Headers uses MIT and glslang includes multiple licenses. The manifest installs the upstream notices. No shader compiler executable or driver is bundled.

For local linking run `packaging/native.sh` from the repository root with CMake, Ninja, Python, a C++17 compiler and Vulkan development headers and loader. The SDK build uses the same script offline with `GGML_VULKAN_SHADERC_SOURCE_DIR`. It keeps a CPU-only ggml registry before enabling Vulkan. Both binaries share the same static llama.cpp build and small adapter for the pinned C++ memory and placement APIs. Only `local-llm-vulkan` links the Vulkan registry, backend, shader compiler and system loader. Check that the [runtime Mesa extension](https://docs.flatpak.org/en/latest/extension.html) supplies the driver on hardware.

Host-native tuning, dynamic backend discovery, OpenMP, RPC, server, tools and examples are disabled. The x86-64 CPU build targets AVX2, BMI2, FMA and F16C. The worker uses at most eight available CPU threads.

## Optional Intel NPU package

After the regular build, run `packaging/npu.sh` once in the prepared tree. It needs network access only to stage the digest-pinned upstream llama.cpp b13368 OpenVINO 2026.5.1 x86-64 binary release. It uses the same headers as the static workers. The official build supplies the OpenVINO backend and NPU runtime missing from the Freedesktop SDK. The script selects only the engine libraries, a fixed host CPU support module, OpenVINO NPU plugin and dependencies. No automatic plugin enumeration by ggml, RPC tool, server or OpenVINO CPU or GPU plugin is packaged. The MIT llama.cpp license, OpenVINO licensing and redistribution notices and Rust dependency notices ship in the companion. The new Rust package reuses locked workspace dependencies. Bubblewrap and the Level Zero driver remain host requirements. See [NPU.md](NPU.md).
