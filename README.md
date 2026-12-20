# Local-llm-rust

A small, local chat client for Linux, planned with Codex. The design uses Rust and egui on Wayland, with llama.cpp for inference and Vulkan for GPU acceleration. Flatpak is the only distribution target.

**Step 06 · Download preview.** In Models, **Download** saves the selected GGUF from Hugging Face to private storage. Nothing downloads on launch. Chat still simulates replies. This build never parses weights, contacts a search provider or saves chats. Use Flatpak 1.18.6 with the v8 spawn portal. [Build the preview](docs/BUILD.md#build-the-preview) or [track implementation](PROGRESS.md).

## Download a model

Open Models with **Ctrl+2** and check the size before clicking **Download**. Cancel from any tab or enable **Lock offline** in Settings. Use **Resume** for an eligible partial file or **Restart** to request the whole file again. A transfer never resumes automatically. **Delete file** requires confirmation.

The supervisor checks length and SHA-256 before publication. After restarting, **On disk** indicates presence only. The inference step must verify the file again before loading.

## Try the offline demo

1. Press **Ctrl+2** for Models, then **Ctrl+D** or **Try demo** to simulate a transfer without network or disk access to model files.
2. Press **Ctrl+1** to focus the chat draft. Enter sends, Shift+Enter inserts a newline and Esc stops a reply. Use Tab and Space to reach and activate controls.
3. Open Settings with **Ctrl+3**. Locking offline cancels active transfers. The preview never contacts the example search endpoint.
4. Leave a ready model unfocused for two minutes. Check that it stays unloaded when you return and your draft is intact.

Run the installed preview offline with `flatpak run --user --unshare=network io.github.secure_code_jpg.LocalLlm`. This disables real downloads. If isolation is unavailable, startup fails.

## Planned behavior with real models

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

Flatpak grants network access for the app as a whole. The supervisor seals its socket access before launching the offline UI. A fresh transfer sandbox gets one approved model and offset. It has no access to app files. No analytics, remote inference, background updates or listening server.

The demo and installed file list remain available offline. [SearXNG setup and offline controls](docs/NETWORK.md) · [Security boundaries and reporting](SECURITY.md)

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
