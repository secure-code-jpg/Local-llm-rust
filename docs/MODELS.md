# Model catalog and inference

[The catalog](../catalog/models.json) is the single source of truth for downloads. These are text-only, single-file Q4_K_M GGUF conversions. No vision projector, remote tokenizer, Python model code or extra downloads. The four artifacts total **10,061,386,784 bytes**. Allow room for temporary files and an existing good copy during replacement.

| ID | Upstream card | GGUF file metadata | Context / maximum new tokens | Thinking |
| --- | --- | --- | ---: | --- |
| fast | [Qwen3.5-0.8B](https://huggingface.co/Qwen/Qwen3.5-0.8B) | [Unsloth](https://huggingface.co/unsloth/Qwen3.5-0.8B-GGUF/blob/main/Qwen3.5-0.8B-Q4_K_M.gguf) | 2048 / 512 | Off |
| search | [Lucy 1.7B](https://huggingface.co/Menlo/Lucy) | [mradermacher](https://huggingface.co/mradermacher/Lucy-GGUF/blob/main/Lucy.Q4_K_M.gguf) | 4096 / 1024 | Off |
| medium | [Qwen3.5-4B](https://huggingface.co/Qwen/Qwen3.5-4B) | [Unsloth](https://huggingface.co/unsloth/Qwen3.5-4B-GGUF/blob/main/Qwen3.5-4B-Q4_K_M.gguf) | 8192 / 2048 | Off |
| large | [Qwen3.5-9B](https://huggingface.co/Qwen/Qwen3.5-9B) | [Unsloth](https://huggingface.co/unsloth/Qwen3.5-9B-GGUF/blob/main/Qwen3.5-9B-Q4_K_M.gguf) | 8192 / 4096 | Off |

All four presets use the direct answer template to avoid spending the reply window on hidden generation. Memory use and response time depend on the device. Use Medium by default when installed. Let the user choose among installed models otherwise. Lucy can work locally without a network grant. When online, sending a message with Lucy selected starts its [search workflow](NETWORK.md#search-flow). Its history-free query step has a separate 32-token limit.

## Establishing trust

The 2026-12-17 snapshot uses the file-history commit, displayed artifact SHA-256 and exact Git LFS pointer size for each file. These are upstream metadata, not measurements from local binary downloads. The links above are human references and may change. Only pinned revisions go into requests.

1. At integration, inspect the upstream card, conversion provenance and license of each artifact, including derivative terms. Record notices. Validate the three-line pointer at `https://huggingface.co/{repository}/raw/{revision}/{filename}`. Compare `oid sha256` and `size` to the catalog. The Xet object hash is different. Mismatches block that preset.
2. Test an authorized full download from the corresponding `resolve` URL. Independently measure bytes and SHA-256. A matching hash checks identity against the catalog, not the safety or honesty of a publisher. Never learn trusted hashes from the same live response being checked.
3. Validate schema, unique IDs, approved repository/filename pairs, ASCII-only path components, revision/digest lengths, positive bounded sizes and sane token limits before embedding. Keep the compiled catalog inside the read-only application. Changes require human-readable review and regression tests.
4. Only the supervisor can write the private model store. Use owner-only directories, generated names, exclusive temp files, no symlinks or traversal, regular-file checks, one writer and atomic rename. Never modify a mapped file in place. Delete only the exact selected artifact after worker exit.
5. Verify a cold file before first use in a session. Reuse verification in that session only for the unchanged object under exclusive app ownership. Tie the record to digest, device, inode, size, change and modification times. Check before and after hashing and before handoff. Invalidate on changes or uncertainty. Avoid holding open weight mappings outside the engine. Test replacement during verification and handoff.

## Step 05 review · 2026-12-17

All four raw LFS pointers at the catalog revisions matched their listed byte counts and SHA-256 values. [Offline copies](../catalog/pointers) are named by preset and commit. The Rust build script checks them against the strict catalog and approved publisher, upstream and filename combinations. No build fetches model metadata. Full payload verification remains a separate authorized test.

| Preset | Upstream license evidence | Conversion evidence |
| --- | --- | --- |
| Fast | [Qwen 0.8B license](https://huggingface.co/Qwen/Qwen3.5-0.8B/blob/2fc06364715b967f1860aea9cf38778875588b17/LICENSE) | [Unsloth card](https://huggingface.co/unsloth/Qwen3.5-0.8B-GGUF/blob/ed4bdcdbcce9f095bb49e8759176c64e45fa294b/README.md) |
| Search | [Menlo Lucy card](https://huggingface.co/Menlo/Lucy/blob/373496db6fedb42a5c99098b603b4253ec7137bf/README.md) and [Qwen3 1.7B license](https://huggingface.co/Qwen/Qwen3-1.7B/blob/70d244cc86ccca08cf5af4e1e306ecf908b1ad5e/LICENSE) | [Pinned quantization note](https://huggingface.co/mradermacher/Lucy-GGUF/blob/179aa49f70c3610a826e107c30d39b588a13bc9a/README.md) and [later converter card](https://huggingface.co/mradermacher/Lucy-GGUF/blob/18701fdd51e6bdb678d13edfcb577630a532715a/README.md) |
| Medium | [Qwen 4B license](https://huggingface.co/Qwen/Qwen3.5-4B/blob/851bf6e806efd8d0a36b00ddf55e13ccb7b8cd0a/LICENSE) | [Unsloth card](https://huggingface.co/unsloth/Qwen3.5-4B-GGUF/blob/720bb031aae5488eae5d6a78768e6d826662b2ae/README.md) |
| Large | [Qwen 9B license](https://huggingface.co/Qwen/Qwen3.5-9B/blob/c202236235762e1c871ad0ccb60c8ee5ba337b9a/LICENSE) | [Unsloth card](https://huggingface.co/unsloth/Qwen3.5-9B-GGUF/blob/99a1b2185534379e6e8b5ec869da25d3e7b3f73c/README.md) |

The Qwen licenses and Unsloth cards identify Apache-2.0. Menlo identifies Lucy as an Apache-2.0 derivative of Qwen3-1.7B. The pinned mradermacher note credits Menlo but omits terms. The later card identifies the same base and Apache-2.0. The artifact revision is unchanged. These are third-party quantizations. No weights ship with the app. Before redistributing any weights, include the applicable license, retain required attribution and notices and identify modifications.

## Engine ownership

- Generate bindings from the same headers used to compile the pinned [llama.cpp C API](https://github.com/ggml-org/llama.cpp/blob/v1.2.0/include/llama.h). Wrap handles in single-owner Rust types. Keep model, context, batch and callback state on their owning worker threads. Drain work before teardown. Never pass pointers over IPC.
- Map the single read-only model where supported. Keep memory locking off. Tune compute batches conservatively. Check for Stop between bounded prefill chunks and decode steps. Native cancellation support varies by backend. Keep the process exit watchdog independent.
- Verify model-specific templates against reference fixtures. The native basic template helper supports a subset of formats. Use reviewed, versioned formatting for these presets when necessary. Never evaluate arbitrary templates as programs. Use the proper thinking switch for Qwen3.5. Suppress hidden reasoning from saved chats and subsequent prompts.
- Count actual tokens including roles, system instructions, query excerpts, generation markers and output reserve. Keep the newest complete turns, show when earlier turns drop and reject an oversized single request with an explanation. Stream valid UTF-8 across split tokens. Stop on end tokens, cancellation or the selected bound.
- Replay the empty thinking marker and exact answer whitespace on completed direct turns. This can cost a few extra context tokens per turn. Reuse only an exact live prefix in non-Search chat. Rebuild context from local history after unload. Clear prior state on new conversation. No persistent KV cache and no second resident model to rewrite a query.

## GPU and memory

Use Vulkan with the standard Flatpak graphics extension. Prefer an Intel integrated device, avoid software Vulkan adapters, and choose CPU when the target device is unavailable. No vendor-specific second backend or hard-coded device model. Show the backend, actual layer placement and context used. Do not label system RAM as additional VRAM.

- Query device capabilities and available memory through [ggml](https://github.com/ggml-org/llama.cpp/blob/v1.2.0/ggml/include/ggml-backend.h). Treat [Vulkan heap budget](https://docs.vulkan.org/refpages/latest/refpages/source/VK_EXT_memory_budget.html) as advisory. Read available host memory and applicable process limits when accessible. Missing host memory counters stop the load. When cgroup limits are hidden, also cap the worker at half of total RAM. Apply the tightest budget and subtract 256 MiB for staging. On a memory refusal show estimated and usable GiB.
- On shared memory, count weights, KV cache, recurrent state, working buffers, staging and application/desktop headroom against the same physical pool. Apply the GPU budget as an additional ceiling for offloaded allocations. Never add free host and GPU figures. Initially leave about 4 GiB of system headroom, refine from measurements and reduce optional allocations before encroaching on it.
- Start with FP16 KV, automatic flash attention when supported, a bounded batch and as many layers as fit both budgets. Use actual backend estimates and allocation results. Disk size alone is insufficient. Prevent simultaneous loading during a switch.
- If allocation fails, destroy the worker before a single lower-budget attempt with fewer GPU layers and smaller batches. Try CPU once if host memory permits. CPU fallback still needs system RAM. Ask before reducing the chosen context or changing models. On persistent failure show the smaller presets, keep chat intact and wait for a user action.
- Stop sampling metrics when no worker exists. While idle, sleep on events. Avoid per-token allocation storms, repeated cold hashing and continuous GPU polling. Compare CPU and Vulkan with matched workloads before changing defaults. See [validation](TESTING.md).
