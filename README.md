# Local-llm-rust

A small, local chat client for Linux, planned with Codex. The design uses Rust and egui on Wayland, with llama.cpp for inference and Vulkan for GPU acceleration. Flatpak is the only distribution target.

**Step 07 · CPU inference preview.** With no installed models the app opens the interactive demo. When the private store contains a catalog model, select it in Models and choose Load or send a message from Chat. The supervisor verifies the file before starting the offline CPU worker. Esc stops generation. Chat stays in memory. No weights are bundled. In-app downloads and search are still unavailable. Use Flatpak 1.18.6 with the v8 spawn portal. [Build the preview](docs/BUILD.md#build-the-preview) or [track implementation](PROGRESS.md).

## Try the demo with an empty store

1. Press **Ctrl+2** for Models, then **Ctrl+D** to simulate downloading the selected preset. Try interrupting and resuming a download. Wait for verification.
2. Press **Ctrl+1** to focus the chat draft. Enter sends, Shift+Enter inserts a newline and Esc stops a reply. Use Tab and Space to reach and activate controls.
3. Open Settings with **Ctrl+3**. Locking offline cancels the simulated transfer. The preview never contacts the example search endpoint.
4. Leave a ready model unfocused for two minutes. Check that it stays unloaded when you return and your draft is intact.

Run the installed preview offline with `flatpak run --user --unshare=network io.github.secure_code_jpg.LocalLlm`. The preview makes no network requests. If isolation is unavailable, startup fails.

## CPU reference

The development build recognizes only the [catalog](catalog/models.json) filenames under the Flatpak app’s private data directory in `models/` (0700). Provisioned files must be regular, owner-only, single-link files with mode 0400. The loader checks exact bytes and SHA-256. There is no file picker or arbitrary import path. See the [authorized Fast fixture test](docs/TESTING.md#cpu-reference).

CPU mode uses preset context and response limits, greedy decoding and up to eight available CPU threads. A notice reports when older turns are omitted. New chat starts with an empty context. The search preset works as a local text model only.

## Planned behavior with downloads

1. Open **Models** and download one of the four pinned GGUF files. No model downloads on first launch.
2. In **Chat**, select a model and send a message. The first request loads it. Answers stream locally. Stop a response or unload the model at any time.
3. To search, explicitly select **Web search** with Lucy, review the query and destination, then approve one request. Results come back as numbered snippets with source links. Local chat never silently becomes a search.
4. Leave the window in the background for two idle minutes and the model process exits. The conversation stays available. Returning to the window alone does not reload the model.

A running answer can finish in the background. Its two minutes start after completion or cancellation. Wayland does not reliably report minimization, so an unfocused window can also qualify. See [lifecycle and memory](docs/ARCHITECTURE.md#idle-unload).

## Model choices

| Preset | Text model | Download | Best use |
| --- | --- | ---: | --- |
| Fast | [Qwen3.5-0.8B](https://huggingface.co/unsloth/Qwen3.5-0.8B-GGUF) | 533 MB | Short replies and rewrites |
| Search | [Menlo Lucy 1.7B](https://huggingface.co/mradermacher/Lucy-GGUF) | 1.11 GB | Search queries and source summaries |
| Medium · default | [Qwen3.5-4B](https://huggingface.co/unsloth/Qwen3.5-4B-GGUF) | 2.74 GB | Everyday chat and code |
| Large | [Qwen3.5-9B](https://huggingface.co/unsloth/Qwen3.5-9B-GGUF) | 5.68 GB | Longer reasoning tasks |

One model in memory at a time. Sizes are rounded disk downloads, not memory requirements. [Exact files and hashes](catalog/models.json) · [Model policy](docs/MODELS.md)

## Privacy and permissions

| Flatpak grant | Intended use |
| --- | --- |
| `--socket=wayland` | Display the window |
| `--device=dri` | Render the UI and accelerate inference |
| `--share=network` | Explicit model downloads and individual approved searches |

Flatpak grants network access for the app as a whole. The supervisor seals its socket access before launching the offline UI. Only a separate [test installation](docs/TESTING.md#installed-isolation-checks) contains dummy inference and transfer workers. No analytics, remote inference, background updates or listening server.

Once downloads are implemented, the goal is to keep local chat available after you revoke network access in Flatpak and restart the app. [SearXNG setup and offline controls](docs/NETWORK.md) · [Security boundaries and reporting](SECURITY.md)

## Building the project

| Document | Use |
| --- | --- |
| [Implementation plan](PLAN.md) | Ordered tasks, reasoning levels and exit criteria |
| [Agent instructions](AGENTS.md) | Scope, workflow and handoff rules |
| [Progress](PROGRESS.md) | Current step, evidence and remaining risks |
| [Architecture](docs/ARCHITECTURE.md) | Process boundaries, UI and state transitions |
| [Build notes](docs/BUILD.md) | Dependencies, offline builds and packaging |
| [Test plan](docs/TESTING.md) | Negative tests, resource measurements and release gates |

The repository includes the [GNU General Public License v3](LICENSE). Model weights are downloaded separately and have their own terms.
