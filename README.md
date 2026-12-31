# Local-llm-rust

Local LLM is a Wayland-only Flatpak for Linux. It uses Rust and egui for the interface and llama.cpp in a separate offline worker. The default is Intel integrated graphics via Vulkan with automatic CPU fallback. Physical GPU performance remains unverified.

**Local LLM 1.0** includes the Wayland text clipboard. No model weights are bundled. Chat stays in memory. Sending a message with **Search** selected uses the web when online.

Earlier builds completed [Fast offline chat](https://github.com/secure-code-jpg/Local-llm-rust/actions/runs/50749815949) and [Search and Large checks](https://github.com/secure-code-jpg/Local-llm-rust/actions/runs/52113726569). The 1.0 clipboard, Medium, full desktop behavior and physical Intel graphics still need [verification](PROGRESS.md).

## Optional Intel AI Boost

The [NPU companion](docs/NPU.md) adds offline Fast or Medium chat and a separate opt-in agent for short text files. The agent sleeps between changes and can create new text reports only in an approved results folder. The Flatpak keeps its existing permissions. Physical NPU tests are pending.

## Install Local LLM 1.0

Download the Flatpak and checksum from [v1.0](https://github.com/secure-code-jpg/Local-llm-rust/releases/tag/v1.0). For Intel AI Boost, also download the companion archive and its separate checksum, then follow the [NPU instructions](docs/NPU.md). For the regular app, close Local LLM and run these commands in the download folder.

```sh
sha256sum --check LocalLlm-1.0.sha256 &&
flatpak install --user --reinstall --bundle ./LocalLlm-1.0.flatpak &&
flatpak run --user io.github.secure_code_jpg.LocalLlm
```

Choose **Search** in Chat and press Enter to [ask Lucy about the web](#ask-lucy-about-the-web). Version 0.9 uses the older manual search workflow.

## Install from source

Use x86-64 Linux, a Wayland session and the Freedesktop 26.08 runtime. The tested host is Flatpak 1.18.6. Isolation requires spawn portal version 8 or later and a filtered session bus. Follow the [build instructions](docs/BUILD.md#build-the-preview) to prepare sources and build a local candidate. From that checkout, verify and install it, then start with network access revoked.

```sh
(cd dist && sha256sum --check SHA256SUMS)
flatpak install --user --bundle dist/LocalLlm.flatpak
flatpak run --user --unshare=network io.github.secure_code_jpg.LocalLlm
```

If you already have a model installed, you can chat offline. To download your first model, close the offline window and launch normally. See [upgrades and data removal](docs/BUILD.md#upgrade-and-removal) before uninstalling.

On Secureblue, leave hardened_malloc enabled. The supervisor recognizes the [read-only allocator override](SECURITY.md#supervisor-and-child-isolation). Child sandboxes have no host OS mount. No additional filesystem permission is required.

## Download a model

```sh
flatpak run --user io.github.secure_code_jpg.LocalLlm
```

Open Models with **Ctrl+2** and check the size before clicking **Download**. Cancel from any tab or enable **Lock offline** in Settings. Use **Resume** for an eligible partial file or **Restart** to request the whole file again. A transfer never resumes automatically. **Delete file** requires confirmation.

The supervisor checks length and SHA-256 before publication. After restarting, **On disk** indicates presence only. The supervisor verifies the file before loading. Unload the current model before downloading or deleting files.

## Keyboard controls

- **Ctrl+1** opens Chat and focuses the draft. With a model installed, Enter sends, Shift+Enter adds a line and Esc stops a reply.
- **Ctrl+2** opens Models. If the selected model is missing or partially downloaded, Chat keeps your draft until you choose an installed model and send it.
- **Ctrl+3** opens Settings. Locking offline cancels active transfers. Editing the search endpoint never contacts a server.
- In builds with scrolling selection, drag toward the top or bottom edge of the chat to scroll while selecting. You can also hold the left mouse button and use the wheel. The selection stays in place when its start scrolls offscreen.
- Click chat text, then hold **Shift** and use the arrows or **Page Up** and **Page Down** to extend the selection. **Ctrl+Shift+Home** and **Ctrl+Shift+End** extend it to the start or end of the chat.
- **Ctrl+A** selects the whole conversation when chat text has focus, including replies and sources outside the window. In the draft it selects only the draft.
- **Ctrl+C** copies selected text from a question, reply or draft to the Wayland clipboard. **Ctrl+V** pastes into the focused text field and **Ctrl+X** cuts editable text. Highlighting text alone leaves Wayland’s primary selection unchanged.

## Intel integrated graphics

The app tries Intel Vulkan first. For CPU only, open **Settings** with **Ctrl+3** and clear **Prefer Intel integrated graphics (Vulkan)**. The session preference applies at the next load. If a model is already loaded, finish or stop the reply and click **Reload model** to switch while keeping the chat. The status shows the active backend, GPU layers including the output layer, and context size in tokens. **CPU fallback** means the GPU load could not complete.

The worker reserves about 4 GiB for the system. A memory refusal shows the estimate and usable budget. Close other applications and retry or choose a smaller preset in Models. A failed reply stays visible and is never sent again automatically. [Step 10 hardware validation](docs/TESTING.md#intel-hardware-checks) is pending.

## CPU reference

The development build recognizes only the [catalog](catalog/models.json) filenames under the Flatpak app’s private data directory in `models/` (0700). Provisioned files must be regular, owner-only, single-link files with mode 0400. The loader checks exact bytes and SHA-256. There is no file picker or arbitrary import path. See the [authorized Fast fixture test](docs/TESTING.md#cpu-reference).

CPU mode uses preset context and response limits, greedy decoding and up to eight available CPU threads. A notice reports when older turns are omitted. New chat starts with an empty context. The Search preset also works offline for ordinary chat.

Fast, Medium and Large skip processing earlier tokens when the whole previous turn still matches the start of the next prompt. Keep the model loaded for this to help. A line under replies shows model time to the first token, generation speed when measurable and how many prompt tokens were reused on a hit. Loading, web requests and Lucy’s query planning are outside the answer timing. Lucy always starts each pass fresh.

## Chat workflow

1. Open **Models** and download one of the four pinned GGUF files. No model downloads on first launch.
2. In **Chat**, select a model and send a message. The first request loads it. Answers stream locally. Stop a response or unload the model at any time.
3. Leave the window in the background for two idle minutes and the model process exits. The conversation stays available. Returning to the window alone does not reload the model.

Visible chats keep updating even when another window has keyboard focus. The display spreads bursts over a few frames. A pause in generation can still leave a gap. For online Lucy, sources appear above the reply and the opening text waits for a valid citation number. Later citations are checked as they arrive.

A running answer can finish in the background. Its two minutes start after completion or cancellation. The supervisor counts time spent asleep and checks the deadline on resume. Switching waits for the old worker to exit. If exit cannot be confirmed, model controls stay disabled so you can copy the chat before closing. Wayland does not reliably report minimization, so an unfocused window can also qualify. See [lifecycle and memory](docs/ARCHITECTURE.md#idle-unload).

## Ask Lucy about the web

Install **Search** (Menlo Lucy) in Models. In Chat, choose **Search**, type a question such as “What are today’s top news headlines?” and press **Enter** or **Send online**. Lucy chooses search words, the app retrieves results and reads up to three public HTTPS pages, and Lucy answers with numbered sources. Esc stops the turn. The Flatpak includes SearXNG and requires no separate service.

**Privacy.** Keep personal information out of online questions. Search terms come from the current message only, up to 512 UTF-8 bytes. Bing and Mwmbl normally receive those terms. General headline requests use the BBC and Guardian world feeds for the current UTC day without sending search terms. An optional [SearXNG server](docs/NETWORK.md#searxng-setup) replaces both built-in routes. Search providers and sites visited can see your IP address. Earlier messages stay out of both the search and the answer prompt.

Sources distinguish pages read from search excerpts. Some sites block automated requests or require JavaScript. The app checks citation numbers. Check important claims against the listed links. **Settings → Lock offline** keeps Lucy local. Fast, Medium and Large always answer offline.

## Model choices

| Preset | Text model | Download | Best use |
| --- | --- | ---: | --- |
| Fast | [Qwen3.5-0.8B](https://huggingface.co/unsloth/Qwen3.5-0.8B-GGUF) | 533 MB | Short replies and rewrites |
| Search | [Menlo Lucy 1.7B](https://huggingface.co/mradermacher/Lucy-GGUF) | 1.11 GB | Search queries and source summaries |
| Medium · default | [Qwen3.5-4B](https://huggingface.co/unsloth/Qwen3.5-4B-GGUF) | 2.74 GB | Everyday chat and code |
| Large | [Qwen3.5-9B](https://huggingface.co/unsloth/Qwen3.5-9B-GGUF) | 5.68 GB | Detailed answers and longer text |

One model in memory at a time. Sizes are rounded disk downloads, not memory requirements. [Exact files and hashes](catalog/models.json) · [Model policy](docs/MODELS.md)

## Privacy and permissions

| Flatpak grant | Intended use |
| --- | --- |
| `--socket=wayland` | Display the window and share clipboard text |
| `--device=dri` | Render the UI and accelerate inference |
| `--share=network` | Explicit downloads and online Lucy turns |

Flatpak grants network access for the app as a whole. The supervisor seals its socket access before launching the offline UI. A fresh transfer sandbox gets one approved model and offset or one search request or a bounded list of result pages. It has no access to app files. No analytics, remote inference, background updates or listening server.

You can view installed files and chat with downloaded models offline. [SearXNG setup and offline controls](docs/NETWORK.md) · [Security boundaries and reporting](SECURITY.md)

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
