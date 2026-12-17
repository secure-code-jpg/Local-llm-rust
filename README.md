# Local-llm-rust

A small, local chat client for Linux, planned with Codex. The design uses Rust and egui on Wayland, with llama.cpp for inference and Vulkan for GPU acceleration. Flatpak is the only distribution target.

**Planning stage.** This repository contains the implementation plan, model catalog and acceptance tests. There is no runnable application yet. [Track implementation](PROGRESS.md) or [start the next step](AGENTS.md).

## How it should work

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

Flatpak grants network access for the app as a whole. The design adds separate offline sandboxes for the UI and inference, a restricted supervisor and short-lived network helpers. These controls still need to pass the [isolation tests](docs/TESTING.md). No analytics, remote inference, background updates or listening server.

After downloading, revoke network access in Flatpak and fully restart the app for an independent offline guarantee. Local chat continues to work. [SearXNG setup and offline controls](docs/NETWORK.md) · [Security boundaries and reporting](SECURITY.md)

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
