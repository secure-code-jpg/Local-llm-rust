# Implementation plan

Build one Linux Flatpak with a small Rust/egui UI, four on-demand text models, optional SearXNG and no network path from inference. Ship offline chat first. Keep the model and network helpers disposable. Treat every acceptance criterion below as work to prove.

Start with [agent instructions](AGENTS.md). Track results in [progress](PROGRESS.md). Test IDs refer to [the acceptance suite](docs/TESTING.md). Step numbers give the recommended order. Dependencies identify which work can still proceed if a hardware or integration check is blocked.

| Step | Deliverable | Reasoning | Depends on | Proof |
| --- | --- | --- | --- | --- |
| 01 | Flatpak skeleton | Medium | — | B1 |
| 02 | Isolation proof with dummy processes | Extra high | 01 | S1–S4 |
| 03 | Typed messages, lifecycle and timer | High | 01 | L1–L3 |
| 04 | Chat, Models and Settings | Medium | 02, 03 | U1, L4 |
| 05 | Reviewed catalog and local storage | High | 01 | M1–M3 |
| 06 | Explicit downloads | Extra high | 02–05 | N1–N4 |
| 07 | Local CPU inference | High | 02–05 | I1–I3 |
| 08 | Vulkan and automatic memory fitting | Extra high | 07 | B1, synthetic memory and fallback checks |
| 09 | Real unload, switching and recovery | High | 04, 07, 08 | L1–L5, P1 |
| 10 | Validate Intel hardware on Wayland | High | 08, 09 | G1–G3, P1–P3 |
| 11 | Lucy with one-shot SearXNG | Extra high | 06, 09 | W1–W4 |
| 12 | Security and performance review on CPU | Extra high | 01–09, 11 | S1–S4, CPU P1–P3 |
| 13 | Reproducible Flatpak candidate and handoff | High | 12 | B1–B3 |
| 14 | Repeat the full Step 12 review on Intel graphics | Extra high | 10, 12, 13 | Step 12, G1–G3, P1–P3, R1 |

**Medium** covers bounded UI and build changes. **High** covers cross-component ownership, correctness and recovery. **Extra high** calls for explicit threat or failure analysis, negative tests and a second review pass. These are recommendations for the implementing LLM, not runtime settings for the four chat models.

## 01 · Establish the build

- Recheck the [version baseline](docs/BUILD.md) against current stable releases. Check license compatibility, advisories and required SDK components. Pin the resolved set and sources. Leave optional packages out until needed.
- Create the Rust workspace, the proposed app ID, AppStream metadata, icon, launcher, Flatpak manifest, offline source preparation and local validation commands. Build a static welcome screen with no external input or network calls. No web or inference code yet.
- Confirm the installed permission list and Wayland-only startup. Capture the baseline before adding native inference. **Exit** when a clean offline build installs, launches on Wayland and fails clearly without it.

## 02 · Prove isolation before adding sensitive inputs

- Follow the [process matrix](docs/ARCHITECTURE.md#process-boundaries). First use dummy binaries, tiny sentinel files and synthetic traffic. Prove portal availability, descriptor passing, exit reporting and GPU-only sharing.
- Seal the supervisor, then launch the offline children. Test a denied network request directly from each offline role. Exercise one synthetic authorized network child and repeat with the user override denying network. Demonstrate that children cannot see sibling data or the portal.
- Test host portal incompatibility, missing flags, malformed messages, unexpected file descriptors, simultaneous starts and child death. **Exit** only with actual installed-sandbox evidence. If this fails, document the failure and keep real downloads and model parsing disabled.

## 03 · Make state deterministic

- Implement the [wire contract and lifecycle](docs/ARCHITECTURE.md) in pure Rust with fake process handles, bounded messages and an injectable monotonic clock. Distinguish user actions, worker events, transfer events and timer expirations.
- Cover model-switch ordering, stop, unload, foreground return, cancellation, stale IDs, network grants and expiry. Support one resident engine and one authorized network job at most.
- **Exit** when the same event sequence always yields the same effects and stale events can neither unload a newer model nor start any network job.

## 04 · Deliver a usable UI without weights

- Build the three views described in [the UI contract](docs/ARCHITECTURE.md#ui-contract). Exercise empty, loading, streaming, offline, failure and retry states with synthetic data. Add keyboard navigation, selection, visible focus, wrapping, scrolling and Stop.
- Relay real focus changes even if repaint stops. A hidden renderer must never stall the timer or fill a queue. Show a clear explanation of the two-minute fallback.
- **Exit** when a user can navigate all three tabs with the keyboard, see resource and connectivity status, minimize and return without an automatic load.

## 05 · Own files and model identity

- Validate [the catalog](catalog/models.json), provider metadata and license provenance. Generate a read-only embedded table. Never evaluate metadata as code. Define a versioned private layout and handle missing, corrupt or too-new settings safely.
- Implement bounded history, opt-in persistence, single-writer locking, read-only model handoff, atomic changes, cleanup, deletion and exact-byte verification. Test all file operations with tiny fixtures.
- **Exit** when a partial, altered or substituted file cannot reach the model parser, and restarting after any interrupted write preserves valid data.

## 06 · Support deliberate downloads

- Build the [transfer helper](docs/NETWORK.md#model-downloads). Feed an enum and offset to a new sandbox. Stream bounded bytes to the supervisor, which owns the file, limit, digest and commit. Add progress, explicit resume, cancel and disk-space errors.
- First use a controlled fixture. Then, only with an authorized live test, fetch the fast preset and validate the artifact. Revoke networking, restart and confirm the file remains available.
- **Exit** when both success and failure paths leave no online helper behind, and an unapproved destination or bad digest never produces a usable model.

## 07 · Establish the CPU reference

- Build the pinned native library and minimal safe adapter. For development use a deliberately provisioned, verified fixture if the download step is incomplete. Never ship a local arbitrary-file import path.
- Implement tokenization, reviewed chat templates, context budgeting, bounded generation and streaming UTF-8. Carry cancellation across prefill and decode. Use CPU inference inside the isolated worker as the correctness reference.
- **Exit** when a verified fast model responds with Flatpak networking revoked, Stop works, each supported template has a fixture and a failed load returns to a usable UI.

## 08 · Accelerate locally

- Enable Vulkan in the worker alone. Probe the Intel device and reported memory there. Apply the [memory policy](docs/MODELS.md#gpu-and-memory). Keep CPU available when Vulkan is missing or slower. No additional vendor backends.
- **Exit** when the installed build checks pass, synthetic tests cover memory limits and bounded retries, and worker loss preserves the conversation without replay. Verify physical GPU behavior in Step 10.

## 09 · Reclaim memory

- Connect the state machine to engine exit, portal supervision and a background timer independent of frames. Drop contexts, mappings and Vulkan resources by ending the worker. Bound graceful shutdown and prove the forced termination path.
- Exercise all presets, including Large. Preserve active replies while minimized and unload after two idle minutes. Reload only for explicit work and rebuild context from the bounded transcript.
- **Exit** when repeated cycles meet the [memory and idle tests](docs/TESTING.md#performance-and-release), with no orphaned process, stale result, hidden generation or lost conversation.

## 10 · Validate Intel hardware on Wayland

- Run the [Intel hardware checks](docs/TESTING.md#intel-hardware-checks) on the owner’s machine with the installed Flatpak, networking revoked and a verified Fast model. Compare identical CPU and Vulkan workloads. Confirm actual GPU activity, layer placement and responsive Stop.
- Exercise memory pressure, unsupported operations, device loss and fallback. Measure peak shared memory, idle use and recovery after unloading. Use the requested Intel Vulkan preference by default with automatic CPU fallback. Report hardware measurements separately.
- **Exit** when G1–G3 and P1–P3 have sanitized results, GPU work is observed and a constrained run recovers without overlapping workers, unbounded retries or lost chat.

## 11 · Add search without giving the model network access

- Implement [SearXNG setup](docs/NETWORK.md#searxng-setup), endpoint validation, local query drafting, explicit approval and one bounded search job for the displayed provider selection. Support cancellation, invalid JSON, 403, 429, timeout, empty results and missing network access.
- Return bounded excerpts to Lucy with source IDs. Build the source list from the response in trusted code. No page follow-up, arbitrary tools, retry loop, provider fallback or background probing.
- **Exit** when a capture from a controlled endpoint contains only the approved query and fixed parameters, and hostile results cannot trigger follow-up requests.

## 12 · Review the whole system on CPU

- Rerun the security suite on a release-equivalent Flatpak. Use seeded malformed inputs, unexpected child exits, unavailable portal, permission revocation, network loss, long sessions and repeated switches. Compare CPU use, memory, throughput, cancellation and cold start with the isolated reference. Run synthetic GPU policy checks here. Defer physical Intel validation to Steps 10 and 14.
- Inspect dependencies, logging, error messages, generated artifacts and permission deltas. Resolve failures and add regression cases. Keep private diagnostics local.
- **Exit** when the [review checklist](docs/TESTING.md#full-system-review) records evidence for every applicable [security claim](SECURITY.md) and CPU measurement. Fix regressions or identify them as blockers. Record unavailable checks explicitly.

## 13 · Package and document

- Automate only deterministic checks and the network-free build in CI. Use least-privilege read access, immutable action pins and verified build inputs. No credentials for untrusted code, no live API traffic, no weights in build artifacts.
- Check installation, offline startup, upgrade, deletion, uninstall and crash recovery. Include source and license notices, checksums and reproducible build instructions. Document the real minimum portal/runtime and limitations.
- Replace planned README phrasing only for verified functionality. **Exit** when a reviewer can reproduce B1–B3 and the candidate is ready for Step 14.

## 14 · Repeat the full Step 12 review with the GPU

- Use the installed candidate on a Wayland desktop with Intel integrated graphics. Confirm real Vulkan offload and repeat **every** [Step 12 check](docs/TESTING.md#full-system-review), including negative tests, log and artifact inspection, with the GPU worker enabled. Compare against CPU on the same machine and build.
- Repeat G1–G3 and P1–P3, including pressure, device loss, fallback, long sessions and recovery. Step 10 establishes hardware behavior. Step 14 verifies the complete application after search and packaging.
- **Exit** only after all blockers are resolved, the full review has sanitized evidence and R1 passes. Tagging or publishing is a separate owner action.

## Out of scope for the first release

Wikipedia/RAG, embeddings, document import, image/audio inputs, cloud inference, plugins, background services, parallel model residency, X11, other OS targets and other package formats. Preserve clean boundaries for later work without adding dependencies for it now.
