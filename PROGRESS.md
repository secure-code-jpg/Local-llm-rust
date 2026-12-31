# Progress

**4 of 14 steps verified.** Step 13 adds candidate packaging and lifecycle checks. Step 12 passed the installed Fast and headless checks. The full desktop review is open. Step 10 remains deferred and Step 14 repeats all Step 12 checks with Intel Vulkan. Intel Vulkan is preferred by default with CPU fallback. Physical hardware validation is pending. The installed CPU worker answered offline using the verified Fast model. Chat requires an installed model. Keyboard and idle behavior on Sway still need confirmation.

## Step 04 · Select and copy across a scrolling chat

- **In progress.** Keep both ends of a selection as character positions across messages. Drag near either edge, use the wheel with the mouse held down or extend with Shift and navigation keys. Ctrl+A follows focus. Copy reads the selected chat text, including sources and the displayed prefix of a streaming reply. Draft text stays separate.
- **Checked.** Formatting, strict UI Clippy, the UI build and all 10 UI tests passed. A synthetic egui test dragged both ways through five turns and copied Unicode text from offscreen messages. It also checked keyboard extension, select-all and explicit copy. A separate synthetic check of the full chat view verified wheel selection with a stationary pointer and separate chat and draft shortcuts.
- **Next.** In a rebuilt Wayland Flatpak, select across a long reply on Sway, release outside the chat and paste into a separate editor. Native clipboard behavior remains unverified for this change.

## Steps 04 and 07 · Chat layout and token handling

- **In progress.** Reuse measured heights for completed turns outside the viewport. Clear the measurements on resize, display scale changes or chat deletion. Skip repeated character counts while displaying a burst. Borrow ordinary token pieces and buffer only split tags or UTF-8 sequences. Skip both token reversals when there is no history.
- **Checked.** Formatting, the UI build, strict UI and core Clippy and 20 UI and core tests passed. The Rust inference library passed standalone Clippy and three tests without native bindings. In a synthetic 12-turn chat, sampled updates laid out two turns at the bottom and three while scrolled up. The previous UI laid out all 12. Visible answers kept the same positions after resizing and scrolling.
- **Next.** Check streaming, scrolling and text selection in a rebuilt Wayland Flatpak with an installed model. Native inference and desktop behavior remain unverified for this change.

## Step 13 · Local LLM 1.0

- **Release preparation.** Set the workspace version to 1.0.0 and the Flatpak release to 1.0. Updated the installation commands for the regular app and the optional Intel NPU beta. The clipboard change uses the existing Wayland grant.
- **Open checks.** No tests were requested for this release. Step 04 still needs live clipboard verification. Steps 10 and 14 remain open for physical Intel hardware, including the full desktop review. The next action is the Sway clipboard check below.

## Step 04 · Wayland text clipboard

- **In progress.** Enabled native copy, cut and paste through the UI's existing Wayland connection. Only explicit copy or cut exports text. Paste events are capped at the draft's character limit before egui duplicates them. The backend still reads the source text before the cap applies.
- **Reviewed.** Refreshed the lockfile and staged the offline sources. The frozen Linux dependency tree uses egui-winit with smithay-clipboard and excludes arboard, X11 and wgpu. No builds or tests ran.
- **Next.** In a rebuilt Flatpak on Sway, copy a reply into another Wayland editor and paste multiline text back into the draft. Confirm that highlighting a reply alone leaves the primary selection unchanged.

## Steps 07, 13 and 14 · Optional Intel NPU companion

- **Implemented, hardware gate open.** Added separate offline NPU chat and a Fast-only event-driven document agent. Full placement is required. The CPU and Vulkan workers share the existing decoder with this new isolated worker. Flatpak grants are unchanged. See [setup, constraints and controls](docs/NPU.md).
- **Checked locally.** Both helper binaries built against the pinned headers and libraries. Strict workspace and NPU Clippy, workspace tests and a separate bubblewrap broker test passed. A simulated response containing a relative path became report text. The original stayed intact. The checks cover duplicate inputs, hard links, symlinks and refusal to replace a report. A device check on a machine without an accelerator reported it unavailable.
- **Follow-up isolation checks.** A sandboxed negative probe found a native crash when the runtime tried to discover a home directory. The worker now has a private temporary HOME and checks the pinned OpenVINO C device list before registering the ggml backend. A non-accelerator device produced an ordinary failure exit and bad weights returned Verification. Neither test ran inference.
- **Measured locally with synthetic replies.** File-close and atomic replacement events produced new private reports. The broker skipped duplicate content, requested unload after 120 seconds, woke for new input and exited on a broken pipe. Its single thread used about 2.5 MiB RSS with no CPU ticks recorded over the idle interval. This excludes the worker. Kernel checks denied deletion, rename, overwrite, append, truncate, permission changes, named creation, symlinks and network access.
- **Window isolation.** An initial installed run rejected the direct sandboxed window. A controlled Flatpak 1.18.6 probe showed that even with a cleared environment the session bus address was present. Explicitly unsetting it passed the isolation check. The companion now uses the portal's Wayland socket validation and explicitly removes both bus addresses, X11 display and any inherited preload in the separate UI. The regular Flatpak allocator behavior is unchanged. Repeated local workspace, Clippy and broker checks passed.
- **Installed window and broker.** The offline NPU window presented a Wayland frame with the synthetic greeting. The first full CI run then caught two unrelated descriptors passed by the runner into the broker. Reproduced exit 77 locally, marked nonstandard launcher descriptors close-on-exec before selecting each child's pins, and piped diagnostics for both frontends. The same checks now pass locally with extra descriptors and with socket-backed parent diagnostics. The child refuses unexpected descriptors as before. The broker fixture now runs before the long Flatpak build. A separate host build verified pinned runtime extraction and linking.
- **Verified on 56c7118.** [GitHub Actions](https://github.com/secure-code-jpg/Local-llm-rust/actions/runs/52317011894) passed workspace and broker checks, the installed sandbox proof, upgrade and recovery, normal Wayland launches, and the offline NPU window with a synthetic greeting. The packaged companion linked against the pinned runtime. Both model-free Flatpak processes recorded 0.00% of one CPU in the 60-second offline idle sample.
- **Published.** The two packages and their separate checksum files in [v0.10.0-beta.4](https://github.com/secure-code-jpg/Local-llm-rust/releases/tag/v0.10.0-beta.4) matched the verified upload inputs byte for byte when downloaded from the public release. Version 0.9 remains stable.
- **Next hardware check.** Run discovery and complete Fast and Medium turns on physical Intel AI Boost. Measure power, latency, memory release and long-running service behavior across idle periods. These remain unverified.

## Steps 04, 07 and 11 · Continuous chat display

- **Changed.** Separate visibility from keyboard focus for streaming while keeping the background unload timer. Pace only the displayed prefix of a burst over a few frames. The reader keeps draining output, Stop stays immediate and the display sleeps when caught up. Lucy waits for the first valid source number and checks each later citation incrementally. Sources appear above the reply to keep the newest line in view.
- **Checked.** Formatting, strict workspace Clippy and 20 local UI and core tests passed. Synthetic tests covered delayed frames, a large Unicode burst, split and invalid citations, a visible unfocused chat and hidden-window completion. No engine settings, worker permissions, dependencies or network routes changed.
- **Verified on d7f5b5d.** The [installed build](https://github.com/secure-code-jpg/Local-llm-rust/actions/runs/52260681479) passed the sandbox proof, offline search engine check, upgrade, recovery and Wayland startup. The model-free UI used 0.00% of one CPU during the idle minute. A separate synthetic egui check fed a visible unfocused chat 200 characters and immediate completion. It painted 20 additional characters per update for ten updates, then scheduled no further paints.
- **Published.** Both [v0.10.0-beta.3](https://github.com/secure-code-jpg/Local-llm-rust/releases/tag/v0.10.0-beta.3) assets matched the checked build after public download. The [optional cache comparison](docs/TESTING.md#optional-intel-cache-comparison) uses the official tool at the pinned engine revision. Verified the upstream archive digest, version and flag support. Physical Intel measurements remain open.
- **Next.** Review pacing on a physical display during ordinary chat and online Lucy answers. A genuine pause in model output can still leave a gap.

## Steps 07, 08 and 10 · Follow-up latency and shared memory

- **Changed.** Reuse the entire matching decoded prefix in local Qwen chat, skip intermediate prompt outputs and scan only the last logits row directly for greedy decoding. Reuse needs at most 32 KiB of IDs in the same worker. Keep Lucy isolated and leave Vulkan defaults, memory guards, model limits and permissions intact. Display model time to first token, decode throughput and cache hits below replies.
- **Checked.** Local formatting, strict workspace and proof Clippy, 49 workspace tests and six supervisor proof tests passed. Two opt-in network tests stayed disabled. The installed Fast client now checks a multi-batch prompt, a cache hit and a forced replay with the same history.
- **Token selection.** Compare 128 scores at a time and skip blocks with no higher score. The ordered scan still picks the first maximum. On 248,320 synthetic mixed scores, the prior C++ candidate construction and selection loop took 0.62–0.66 ms per call and the Rust block scan took 0.021–0.023 ms across three trials (medians of eleven groups of 50). The scan matched a scalar reference on 8,240 inputs including ties, tails and non-finite scores. Both engine tests and strict workspace Clippy passed. This isolates CPU selection and excludes inference and GPU synchronization.
- **Installed on 53b4342.** The [standard build](https://github.com/secure-code-jpg/Local-llm-rust/actions/runs/52183118216) and [Fast run](https://github.com/secure-code-jpg/Local-llm-rust/actions/runs/52183117707) passed with matching application payloads. Both passed the portal proof, sealed search engine check, Wayland startup, upgrade and offline recovery. The disposable client verified the installed Fast download, Stop, ten exits, background eviction and offline transfer refusal.
- **Observed.** In one CPU comparison the worker reused 306 tokens and reached its first token in 6.08 s. The same synthetic follow-up took 93.92 s on full replay. The loaded worker peaked at 687,408 KiB RSS and measured 0.00% of one CPU during the idle minute. The test measures time to first token on the shared runner. Generation throughput and physical Intel performance remain open.
- **Published.** [v0.10.0-beta.2](https://github.com/secure-code-jpg/Local-llm-rust/releases/tag/v0.10.0-beta.2) contains the standard Flatpak and checksum. Both public assets matched the local verified files byte for byte. Version 0.9 remains stable.
- **Next.** Review first-token latency, cache hits and generation speed in ordinary Intel Vulkan sessions before changing batch sizes or cache precision.

## Step 11 · Automatic Lucy search and page reading

- **Changed.** Enter and Send online in Lucy chat start one private 32-token query plan, one search and up to three public HTTPS page reads. Only words from this question can reach search engines. General world headlines use same-day UTC items from the BBC and Guardian. Display page and excerpt status with checked citation numbers. No previous chat enters either model pass.
- **Isolation.** Keep all inference workers offline. Confirm the search worker has exited before starting the reader. Check each target and its resolved addresses, enforce a shared 25-second deadline, seal networking before parsing, and refuse redirects or recursive loads. Reuse the bundled lxml dependency. No new grants.
- **Local checks.** Targeted UI, core, supervisor and transfer tests, strict Clippy including inference and proof targets, and the separate sealed parser test passed. The UI test covers planning cancellation, a late response, private history and split citations.
- **Prompt check.** The first CI run failed because the inference fixture still assumed that Lucy used an empty generation prefix. Updated the expected bytes for the direct answer template while retaining the one-byte overflow test. Locally 47 tests passed across the workspace excluding the bindings generator. Both isolated tests passed separately. A separate reader check extracted plain text from three live articles selected from same-day BBC and Guardian feeds.
- **Installed on 1e5ea34.** The [standard build](https://github.com/secure-code-jpg/Local-llm-rust/actions/runs/52151608222) and [live model check](https://github.com/secure-code-jpg/Local-llm-rust/actions/runs/52151607853) passed with the same application payload digest. Both passed portal isolation, Wayland surface creation, upgrade, offline recovery and the sealed parser test. In the opt-in run the installed workers handled a loopback query and returned five live SearXNG results with two readable pages in 1.62 s. Lucy selected permitted terms for a second question about current world news, received five same-day headlines and three pages, generated a complete answer with a valid source number, and unloaded. The test uses a disposable client and does not assess factual accuracy.
- **Timing.** The runner used CPU fallback. Load took 1.4 s. Planning and retrieval together took 28.5 s, including 27.9 s of local generation. Answer generation took 322.8 s. These are single observations on shared hardware.
- **Published.** [v0.10.0-beta.1](https://github.com/secure-code-jpg/Local-llm-rust/releases/tag/v0.10.0-beta.1) contains the standard Flatpak and checksum. Both public downloads matched the verified local files. Version 0.9 remains the stable release.
- **Next.** Verify interactive search, physical Intel placement, memory use and latency on a Wayland desktop.

## Steps 08 and 11 · Intel Vulkan preference and built-in SearXNG

- **Changed.** Request Intel Vulkan on the first load by default, retain the CPU control and keep verified worker exit before fallback. The status shows placement independently of the preference.
- **Changed.** Stage the pinned headless SearXNG library and two engines in the Flatpak. Show Bing and Mwmbl before approval. The Rust transfer worker fetches bounded responses, then locks out networking before SearXNG parses and ranks results. No daemon, additional permission or external setup is required. Existing server choices remain optional.
- **Checked.** 32 targeted Rust tests, strict Clippy and formatting passed. The two-engine test passed in a disposable network namespace under the socket denial filter. Reviewed the dependency pins and retained the original manifest grants.
- **Verified on 3919040.** The [normal build](https://github.com/secure-code-jpg/Local-llm-rust/actions/runs/52120723719) and [live search check](https://github.com/secure-code-jpg/Local-llm-rust/actions/runs/52120722992) passed with matching application payload digests. Both passed the sealed engine test, portal isolation, installed Wayland startup, upgrade and offline recovery. The live run used the installed workers with a disposable test client. Lucy received the loopback fixture and then five live results from built-in SearXNG in 1.68 seconds. No local server was needed for the built-in request.
- **Performance.** Vulkan was requested. Lucy fell back to CPU with zero GPU layers, loaded in 1.65 seconds and took 157 seconds to produce visible text on a separate short request. Stop and unload passed. Search timing excludes generation. These single observations do not establish physical Intel GPU performance.
- **Next.** Verify GPU layer placement, memory use and end-to-end search answers on an Intel Wayland desktop.

## Step 07 · Visible answers from Large

- **Installed.** The [standard Flatpak](https://github.com/secure-code-jpg/Local-llm-rust/actions/runs/52109208606) passed. The [first installed model check](https://github.com/secure-code-jpg/Local-llm-rust/actions/runs/52109207225) verified both downloads. Lucy fell back to CPU, received one local result, produced text and unloaded. Large loaded on CPU with the full 8,192-token context. The check failed before confirming a reply and teardown. That run did not distinguish a timeout from an empty reply or an unconfirmed exit.
- **Changed.** Use the direct answer template for Large as for the smaller Qwen models. Preserve weights, context and output limits. Explain expiry of the 10-minute reply window separately from load and memory errors. Record aggregate stage timings and finish codes in the opt-in test, require a complete visible Large answer and confirm unload.
- **Search.** The Rust transfer worker received five usable results through a local official SearXNG container configured with the test environment’s trusted certificates. With the service stopped it reported an unreachable local endpoint. No app permission or trust setting changed.
- **Verified on 7247997.** The [installed model check](https://github.com/secure-code-jpg/Local-llm-rust/actions/runs/52113726569) and [standard build](https://github.com/secure-code-jpg/Local-llm-rust/actions/runs/52113726751) passed with identical application payload digests. Both verified the sandbox, lifecycle and offline Wayland startup. The follow-up also passed 26 targeted local tests and strict Clippy.
- **CPU observations.** Large loaded in 5.6 s with 8,192 context tokens. From submitting a short synthetic request, the first visible text took 56.9 s and the completed answer took 60.2 s. Lucy fell back to CPU, accepted one result from the loopback fixture, and produced text after 124 s on a separate generation request. Stop worked. Both unloaded cleanly. These are single observations on a shared runner. The installed test uses a replacement client and does not measure an interactive search answer.
- **Next.** Measure first text and completion time on physical Intel hardware. Check the desktop search and reload controls, memory pressure, and actual layer placement before deciding on acceleration defaults.

## Steps 07–11 · Loading Large, switching acceleration and using Lucy

- **Changed.** Hidden cgroup counters previously capped loads below the size of the Large weights. Use at most half of physical memory when the hierarchy is hidden. Keep the available memory reserve, staging allowance and visible process, cgroup and GPU limits. Report the estimate and usable budget or the failing load stage in the window.
- **Changed.** Allow changing the Intel preference during a reply. Reload on request once idle and wait for confirmed exit before replacing the worker. Keep CPU as the default pending hardware measurements. Distinguish local Lucy messages from approved searches and identify missing SearXNG, DNS, TLS and HTTP errors.
- **Checked.** 35 targeted Rust tests, formatting, strict Clippy and a separate isolated search test passed, including the unavailable loopback case. With synthetic kernel counters for 16 GiB total and 12 GiB available, the old worker budget rejected a 6 GiB estimate and the new one admitted it. Both rejected it with a visible 4 GiB limit or only 8 GiB available.
- **Next.** The installed results are recorded above. Verify layer placement and performance using the desktop Intel driver.

## Step 06 · DNS results for model downloads

- **Fixed.** The previous resolver rejected every answer with more than 16 entries, including duplicates. The worker now retains a bounded set of distinct public addresses and checks the complete response. A private or reserved address anywhere still blocks the request. The UI distinguishes resolution failure from a blocked address and names the affected host.
- **Checked.** Reproduced the old rejection with the transfer binary in an isolated network namespace using synthetic resolver results. The new worker reached the connection stage with 17 public addresses or repeated answers. Empty results and a private address after the 17 public ones produced distinct failures. 31 targeted Rust tests, formatting and strict Clippy passed.
- **Installed.** The [live Fast run](https://github.com/secure-code-jpg/Local-llm-rust/actions/runs/52079355822) downloaded and verified the model, completed ten offline CPU cycles and confirmed network denial. The [standard build](https://github.com/secure-code-jpg/Local-llm-rust/actions/runs/52079356988) and the separate isolated search test passed.
- **Next.** Retry on the affected desktop. The previous combined message cannot establish the desktop's DNS response.

## Steps 02 and 06 · Secureblue startup and model transfers

- **Changed.** Accept Secureblue’s existing read-only OS override only for the outer process with its matching hardened_malloc library. Keep the child profiles free of host mounts and unset the inaccessible preload in portal spawns. The manifest and approved network destinations are unchanged.
- **Changed.** A single reply frame precedes the raw payload. Loader warnings on stderr can no longer corrupt the validator. Report specific transfer failures without exposing signed links. The opt-in Fast fixture now exercises the packaged downloader before offline CPU loading.
- **Checked.** 39 targeted Rust tests, six proof tests, formatting and strict Clippy passed. Reproduced the startup denial with a real hardened_malloc preload in a disposable namespace. The updated supervisor passed that check and reached the bus check. All four immutable routes returned GGUF prefixes and the expected lengths through the cloud transport. The desktop launch on Secureblue remains unverified.
- **Evidence.** The [installed build](https://github.com/secure-code-jpg/Local-llm-rust/actions/runs/52025566841) passed the isolation, lifecycle and offline Wayland checks. A disposable test with a simulated portal, real hardened_malloc and cloud transport verified Fast twice, including a mid-stream cancellation and resume. Fresh prefixes and tail ranges passed for all four models. Injecting a loader warning broke the previous validator pipe with an integrity error. A blocked connection reproduced the old generic network error.
- **Fixture.** The [first live run](https://github.com/secure-code-jpg/Local-llm-rust/actions/runs/52025583290) exited with status 77 before a download. The fixture now closes inherited runner descriptors and supplies clean standard streams as in the offline test. The production descriptor guard is unchanged.
- **Installed Fast.** The [live run on 184f617](https://github.com/secure-code-jpg/Local-llm-rust/actions/runs/52027815021) passed. The packaged supervisor and transfer worker downloaded Fast using the test client. An independent size and digest check passed. Offline relaunch, ten CPU loads and exits, Stop, idle eviction and network denial passed. The [standard build](https://github.com/secure-code-jpg/Local-llm-rust/actions/runs/52027816217) passed as well.
- **Next.** Verify Secureblue desktop startup, installed cancellation and resume, and the other three complete transfers. The old generic failure alone cannot identify which network check failed on the desktop.

## Step 04 · Model selection · 2026-12-26

- **In progress.** Removed simulated downloads, replies, preview settings and their timer thread. The supervisor inventory now drives Chat and Models from the first frame. An unavailable model leaves the draft intact.
- **Checked.** Seven UI tests and strict UI Clippy passed. The keyboard test checks an empty store, a partial download, loading an installed model and stopping the load. No new dependencies or permissions.
- **Next.** Verify tab navigation across Sway workspaces with `packaging/focus.sh`. Check idle unload separately with an installed model.

## Implementation status

| ID | Work | State | Evidence needed to close |
| --- | --- | --- | --- |
| 01 | Flatpak skeleton | Verified | [B1 on GitHub Actions](https://github.com/secure-code-jpg/Local-llm-rust/actions/runs/50129920138) |
| 02 | Isolation | Verified | [Installed supervisor and synthetic worker checks](https://github.com/secure-code-jpg/Local-llm-rust/actions/runs/50181758792). Verify the Secureblue override on the desktop. |
| 03 | State machine | Verified | [L1–L3](crates/core/tests/lifecycle.rs) and [frame tests](crates/core/tests/wire.rs) |
| 04 | UI | In progress | Mock flow passed in egui. Sway workspace and clipboard checks remain open. |
| 05 | Catalog and storage | In progress | M1–M3 and the Fast handoff passed on the original layout. Repeat the installed handoff with linked home directories and check exit before deletion. |
| 06 | Downloads | In progress | [Installed Fast and offline restart](https://github.com/secure-code-jpg/Local-llm-rust/actions/runs/52027815021) passed. Verify installed cancellation and resume. |
| 07 | CPU | Verified | [Installed Fast, Stop and unload](https://github.com/secure-code-jpg/Local-llm-rust/actions/runs/50301054248) and [UI retry test](crates/ui/src/live.rs) |
| 08 | Vulkan | Implemented | [Flatpak CI](https://github.com/secure-code-jpg/Local-llm-rust/actions/runs/50657253396) passed. Hardware validation is Step 10. |
| 09 | Memory recovery | In progress | [Ten Fast cycles and idle eviction](https://github.com/secure-code-jpg/Local-llm-rust/actions/runs/50749815949) passed. Repeat across presets on the [Wayland desktop](docs/TESTING.md#intel-hardware-checks). |
| 10 | Intel hardware validation | Pending | [G1–G3](docs/TESTING.md#intel-hardware-checks) and P1–P3 on the owner’s Wayland desktop |
| 11 | SearXNG | Implemented | [PR #9](https://github.com/secure-code-jpg/Local-llm-rust/pull/9) merged. Complete W1–W4 with installed Lucy. |
| 12 | Security and performance | In progress | [PR #10](https://github.com/secure-code-jpg/Local-llm-rust/pull/10) covers Fast and headless checks. Finish installed transfers, other models, desktop and matched CPU measurements. |
| 13 | Packaging | In progress | [B1–B3](docs/TESTING.md#candidate-checks) on the installed candidate and a clean rebuild |
| 14 | Full Step 12 review with GPU | Pending | Repeat the [full review](docs/TESTING.md#full-system-review) on physical Intel graphics, compare CPU, then verify R1 |

## Step 05 · Linked home directories · 2026-12-26

- **In progress.** Fixed startup and worker access to a verified model on systems where Flatpak recreates the system link from `/home` to `/var/home`. The common path still uses one open. No new grants or dependencies.
- **Checked.** All seven storage tests and strict storage Clippy passed. A disposable Bubblewrap fixture reproduced `ELOOP` in both paths before the fix. Afterward, direct homes and both spellings of the system link worked. The probe rejected other link targets, nested links, a second writer, a writable model mount and an incorrect inode.
- **Next.** Launch the rebuilt Flatpak on a linked-home system without environment overrides. Load an installed Fast model offline, send a synthetic prompt and confirm unload. The local fixture exercised binding checks without running inference.

## Step 13 · 2026-12-21

- **Implemented.** Added an offline dependency inventory, source and license notices, build inputs, bundle and payload checksums, and an optional two-build comparison. The disposable workflow now checks upgrade, abrupt exit, staging cleanup, offline restart, both uninstall modes and clean reinstall. No new app permissions, runtime dependencies or model downloads.
- **Local checks.** Two runs produced identical notices for 212 Linux build and runtime crates. Font and native provider notices were present. Desktop and AppStream validation passed. A synthetic packaging fixture caught a changed installed binary and a mismatch between rebuilds. The lifecycle driver refused to modify a non-runner profile.
- **Next.** Check [B1–B3](docs/TESTING.md#candidate-checks) in Flatpak CI. The development environment lacks Flatpak. Reproducibility and installed lifecycle behavior remain unverified until the jobs pass. The outstanding Step 12 desktop checks and Step 14 hardware review still block release.

## Step 12 · 2026-12-21

- **Fixed.** A cancelled download could still dispatch after a blocking portal call. The supervisor now consumes the matching inventory approval immediately before writing the request. Cancellation, offline lock or UI loss can revoke it during startup. After transfer it requires both launcher exit and pipe closure, even when disk work ends early. Native worker diagnostics stay out of terminal logs. Descriptor enumeration and Flatpak metadata reads have fixed limits.
- **Checked locally.** Formatting, strict Clippy, 44 workspace tests including the controlled loopback capture and six proof tests passed. The core, supervisor, transfer and storage suites also passed in release mode (30 tests). The new pipe regression covers cancellation, revocation, stale cancellation and repeated dispatch. RustSec at `6fe4086` reported no known vulnerabilities in 383 locked dependencies. No changes to grants, dependencies or native pins.
- **Network loss.** A loopback server cut off a JSON response, then held a separate body open. The HTTP library wraps its deadline error inside a reader error. The helper now distinguishes the lost connection from a timeout at 15 seconds. The repeated local check observed the correct outcomes and no retries.
- **Synthetic review.** A local release harness truncated a 104-byte search frame at every boundary and changed each single bit. All truncated frames failed. No mutation crossed into inference, transfer requests or search reports. Five measured batches each exercised 200 loads across all four presets, 32 turns per load and 64 text fragments per turn. Every fourth turn stopped and every tenth worker exited unexpectedly. Stale output stayed suppressed. Private memory stabilized near 1 MiB in this state and framing harness.
- **Installed checks.** [Standard Flatpak](https://github.com/secure-code-jpg/Local-llm-rust/actions/runs/50749819184) and [opt-in Fast](https://github.com/secure-code-jpg/Local-llm-rust/actions/runs/50749815949) passed on `6dad8dc`. Both verified the five release binaries, Vulkan linkage, three grants, Wayland startup and direct-launch refusals. The disposable proof covered normal and revoked permissions, missing bus, duplicate launch, forced exit and parent loss. The real transfer code returned sanitized results to a synthetic Lucy session and closed its socket and pipe on cancellation during a stalled read. All search traffic was loopback.
- **Artifacts.** Both bundles were about 10.1 MB, close to [main](https://github.com/secure-code-jpg/Local-llm-rust/actions/runs/50746974332). An [earlier run](https://github.com/secure-code-jpg/Local-llm-rust/actions/runs/50748346455) produced 12.0 MB with the same SDK. A local release comparison against main found unchanged direct shared libraries and a combined 56-byte increase for the supervisor and transfer helper. Investigate bundle variance in B3.

| Installed measurement | Result on the disposable runner |
| --- | --- |
| Standard preview, no model | First offline Wayland buffer observed at 0.50 s. UI and supervisor combined PSS was 116.6 MiB after 60 s. |
| Verified Fast, network revoked | First load including verification took 1.102 s. Nine explicit unloads and one automatic eviction after 120 s. All ten exits confirmed. |
| Five warm pairs after warm-up | Median first visible text 4.952 s and completion 5.224 s on the short prompt. Median Stop acknowledgement under 1 ms on the long prompt. |
| Residency and idle | CPU worker peak RSS 662.2 MiB. No worker in the post-eviction samples. Each observed process averaged 0.00% of one core at two-decimal precision in the 60-second baseline, loaded background and unloaded windows. Offline download still refused. |

The Fast run used a test client with the packaged supervisor and CPU worker. It measured visible text and Stop, without collecting prompt or token counts. The first-buffer observation used the actual UI on headless Weston. These measurements do not establish matched throughput, all-preset recovery or GPU behavior.

**Next.** Complete the [review matrix](docs/TESTING.md#full-system-review) with authorized fixtures. Check installed download interruption and offline restart, W1–W4 with Lucy including DNS cancellation, long desktop sessions across presets and CPU P1–P3 against a matched reference. Step 10 remains deferred. Step 14 repeats the entire matrix on physical Intel graphics.

## Step 11 · 2026-12-21

- **Implemented.** Lucy uses a locally editable query, an explicit endpoint and one approval per POST. The existing network helper returns at most five checked excerpts. The offline answer excludes earlier turns. No new Flatpak grants, package versions or model downloads.
- **Checked.** Formatting, strict Clippy and 29 tests passed across core, supervisor, transfer and UI. A separate [loopback capture](docs/TESTING.md#controlled-search-capture) confirmed the exact form and a single connection for each of two fixtures, including a hostile response and a redirect. The UI test dropped late results, ignored a fabricated citation and sent no follow-up. The frozen dependency graph remains Wayland-only.
- **Follow-up.** Step 12 exercised the transfer helper in a disposable Flatpak with a synthetic Lucy state. The installed Lucy model and UI still need the complete W1–W4 pass.

## Step 09 · 2026-12-20

- The supervisor uses a suspend-aware one-shot deadline for idle background workers. Active replies and pending Stop acknowledgments defer the deadline. The UI retains complete chat turns for an explicit reload and stops waking the demo sleeper on live tokens.
- Unload, switching and fallback require a matching portal exit and closure of the worker pipe. The production watchdog escalates against the portal group. If exit cannot be confirmed, model operations remain blocked and the chat stays readable.
- Local lifecycle, timer and pipe checks passed. A synthetic UI session covered all four preset selections, background completion, teardown, history recovery and an unconfirmed exit. The installed proof now stalls a CPU child and requires forced exit before replacement.
- **Next.** Check the installed proof in Flatpak CI, then run L4–L5 and P1–P2 on the Step 10 Wayland machine. Actual preset residency, GPU cleanup and suspend/resume remain unverified. No live model download was used for these checks.

## Step 08 · 2026-12-20

- Added optional Intel integrated Vulkan in a dedicated offline worker. CPU retains its own registry and needs no Vulkan loader. Both use the same verified file, preset and chat protocol. The UI shows the backend, GPU layers and context.
- Added shared-memory fitting using llama.cpp estimates, allocation checks and a bounded retry sequence after confirmed exit. No new Flatpak grants. Staged the four pinned shader dependencies for offline builds.
- Workspace Clippy, memory fitting, retry and partial-reply recovery tests passed. Both release workers built. A synthetic CPU run decoded and reset successfully, a constrained load refused allocation and Vulkan declined a host without an Intel GPU.
- **Deferred to Step 10.** This runner exposes no DRI device. Run [G1–G3](docs/TESTING.md#intel-hardware-checks) on the installed Wayland Flatpak with verified Fast. Confirm real GPU work, responsive Stop and unload, recovery under pressure and matched CPU/Vulkan performance. Keep the hardware gate open until measured.

## Step 07 · 2026-12-20 · [PR #6](https://github.com/secure-code-jpg/Local-llm-rust/pull/6)

- Added a separate CPU-only worker, bounded UI and supervisor pipes, descriptor verification, reviewed text templates, context budgeting, UTF-8 streaming and cancellation. Empty stores retain the simulator. Integrated the Step 06 download controls after PR #5 landed. The supervisor prevents model mutation during inference, and the offline lock stays available in CPU mode. Search remains disabled.
- [Flatpak CI](https://github.com/secure-code-jpg/Local-llm-rust/actions/runs/50301129253) passed workspace checks, all four template fixtures, context and split-output tests, isolation probes and the packaged Wayland preview.
- [Disposable test at `47575db`](https://github.com/secure-code-jpg/Local-llm-rust/actions/runs/50301054248) verified only the pinned Fast weights. With networking revoked, the packaged supervisor and CPU worker loaded the read-only model, streamed visible text, honored Stop, completed another reply and confirmed exit. A test client replaced the window.
- The focused UI session test passed locally. It injects a failed load, retries without replaying the failed turn and checks recovery after worker loss during generation.
- Next, verify interactive streaming and Stop on a physical Wayland desktop. Other weights, native prefill cancellation timing and physical hardware performance remain unverified.

## Step 06 · 2026-12-18 · `step-06/downloads`

- **Delivered.** Download, Cancel, Resume, Restart and Delete file use supervisor-owned private storage. Ctrl+D and Try demo stay synthetic. Each approved transfer gets a fresh helper, no display or model mount, one pinned destination flow and bounded pipes. No new Flatpak grants.
- **Checks.** Rustfmt, workspace Clippy, proof Clippy and 21 tests across the four changed application packages passed. Synthetic checks cover status and range errors, mixed DNS answers, redirect limits, cancellation, validator changes, truncated and corrupt input and preservation of an existing model. The two 64 KiB streaming buffers bound application payload storage independently of file size. No model parsing or GPU work.
- **Authorized probe.** All four immutable Hub routes redirected to `us.aws.cdn.hf.co`. A separate isolated client streamed Fast once and discarded it. All 532,517,120 bytes and the SHA-256 matched the catalog. The test used the cloud transport, so it does not establish installed helper behavior. No signed URLs or weights were retained.
- **Next.** Complete N1–N4 on the installed Flatpak, including interrupted transfer, cancellation during DNS, resume, denial under the network override and an offline restart with the verified file. The [first installed cancellation check](https://github.com/secure-code-jpg/Local-llm-rust/actions/runs/50300952988) caught a helper surviving launcher-only termination. Target the portal-created group and require both exit and byte-pipe closure. Keep the separate Step 04 and Step 05 checks open.

## Step 04 · 2026-12-18

- Chat, Models and Settings use a session-only simulator with the core state machine. No weights, real transfers, history writes or search requests.
- [CI](https://github.com/secure-code-jpg/Local-llm-rust/actions/runs/50186562813) passed Rust tests, including compact keyboard navigation, Shift+Enter, cancellation and synthetic timer expiry. Release packaging and Weston launch passed. Sway automation failed in that run. The separate keyboard harness remains available for manual verification.
- Recheck focus loss and return on a real compositor. The timer uses elapsed monotonic time. Suspend behavior remains unverified.

## Step 02 · 2026-12-18 · [PR #2](https://github.com/secure-code-jpg/Local-llm-rust/pull/2)

- **Release boundary.** The only installed executables are the supervisor and the egui UI. The supervisor connects to the filtered bus and blocks new sockets before it asks portal v8 for a separate offline UI. Direct UI launch fails. The app still requests exactly Wayland, DRI and network.
- **Installed proof.** [The isolated run](https://github.com/secure-code-jpg/Local-llm-rust/actions/runs/50181153662) used a separate app ID, one loopback listener and synthetic files. CPU and GPU probes opened the same pinned inode read-only. Other models, settings, staging, history and a home sentinel stayed hidden. The GPU profile had DRI without a display. The supervisor, a thread started before sealing and the offline children rejected network sockets. Only the approved transfer reached the listener. One-shot and persistent overrides blocked transfers while offline probes still ran.
- **Failure cases.** The tests cover missing portal access, incompatible portal capabilities, divergent seccomp filters, inherited sockets, malformed and role-confused messages, duplicate starts, worker exit reporting and loss of the supervisor with a stalled worker. Older Flatpak 1.14.6 failed the Wayland probe. The app requires v8 and CI builds Flatpak 1.18.6 for the test host.
- **Release checks.** [Full CI at `34bb03be`](https://github.com/secure-code-jpg/Local-llm-rust/actions/runs/50181758792) passed formatting, Clippy, ten distinct Rust tests and installed checks. The 2,473,736-byte bundle opened on headless Weston with and without network sharing and refused missing Wayland. UI process RSS was 133,468–133,576 KiB one second after the first frame, excluding the supervisor. Weston logged a layer cleanup warning when the test stopped the compositor.
- **Limits.** No physical GPU or Vulkan inference measurement. The proof uses synthetic bytes and a fixed-size test message. Model parsing, downloads, real prompts and search remain disabled. RustSec review of newly added packages found no affected version in the checked snapshot.

## Step 05 · 2026-12-17 · step-05/catalog-storage

- **Delivered.** An offline [catalog and provenance review](docs/MODELS.md#step-05-review--2026-12-17), pinned descriptor handoff, single-writer atomic files, versioned settings and bounded opt-in transcripts. The preview has no storage calls, model parser or download path. Permissions are unchanged.
- **Checks.** Verified the four raw pointer files at their pinned revisions. Staged locked sources, ran rustfmt, frozen workspace Clippy with warnings denied, 16 tests, desktop validation and the Wayland dependency check. No applicable advisory found for the storage graph in RustSec snapshot `79da0be5`.
- **M1–M3.** Six storage tests cover catalog mutations, short, oversized and altered streams, simulated disk full and restart around replacement, writer contention, traversal, symlinks, inode swaps during hashing and handoff, cancellation, preferences, opt-in restart and deletion. The warm fixture skipped the digest loop. A writable mount was rejected. Only synthetic data was used.
- **Next.** Exercise the storage library’s verified descriptor through the portal. The Step 02 proof uses its own synthetic file. Confirm rejection of a different binding and worker exit before deletion.

## Step 03 · 2026-12-17 · `step-03/state-machine`

- **Core.** Added a pure Rust supervisor state machine with an injected clock, one engine, one transfer and one pending switch. See the [integration contract](docs/ARCHITECTURE.md#step-03-integration-contract). The preview remains unchanged.
- **Evidence.** Seven core tests passed with locked, staged sources. L1–L3 cover the 120-second boundary, refocus, stale timers and tokens, switching, Stop and background completion at 180 seconds followed by shutdown at 300. Also checked one-use approvals, revocation, timeout races, deletion, exit ordering and malformed or role-confused frames.
- **Resources.** An optimized x86_64 probe processed 100,000 synthetic plain token frames with borrowed text and reused buffers. State occupied 184 bytes inline, excluding strings and buffers. No model, GPU or installed-app measurements were taken.
- **Dependencies.** Reviewed the new pins against RustSec snapshot `79da0be`. serde_json 1.0.157 includes the fix for RUSTSEC-2026-0649. No new Flatpak grants.
- **Next.** Integrate the core with the UI in Step 04 and verify focus events and timer delivery.

## Step 01 · 2026-12-17 · [PR #1](https://github.com/secure-code-jpg/Local-llm-rust/pull/1)

- **Checks.** Rustfmt, Clippy with warnings denied, three session tests and desktop, AppStream and feature checks passed. A clean runner staged locked sources and built a release Flatpak with downloads disabled.
- **Installed app.** The desktop launcher, metainfo and icon were installed. The exported grants were exactly Wayland, DRI and network. With network revoked, the app committed a window buffer on headless Weston and refused a missing Wayland session even with DISPLAY set.
- **Baseline.** At `df863880` the bundle was 2,411,240 bytes. The UI process used 132,744 KiB RSS (129.6 MiB, including shared pages) one second after its first observed frame. These measurements are for a headless runner. Hardware acceleration, idle CPU and GPU use, and model memory remain unverified.
- **Dependency review.** Checked the compiled Linux packages against the RustSec advisory database on 2026-12-17. No applicable open advisory was identified in this snapshot. Recheck after any lockfile change. See [build notes](docs/BUILD.md) for the toolchain and dependency scope.
- **Limits.** The preview has no chat, HTTP client, inference or per-process network restrictions. The ordinary launch retains the manifest network grant. Begin step 02 with the [process matrix](docs/ARCHITECTURE.md#process-boundaries) and S1–S4 in [the test plan](docs/TESTING.md).

## Planning notes

- 2026-12-17 · Planning. Inspected upstream release metadata, Flatpak portal flags, engine API, Wayland limitations and Hugging Face file pointers. Recorded four candidate pins totaling 10,061,386,784 bytes. No full model payload was fetched or executed. Verify the pinned bytes before release.
- In step 04, first demonstrate focus events while the compositor suppresses redraws. A true minimized state is unavailable on many Wayland systems.

## Updating this file

Use **Ready**, **In progress**, **Blocked**, **Pending** or **Verified**. Change the summary and table together. A specification or a successful compilation alone cannot close an implementation step. Keep the newest handoff near the top.

```text
Date / step / revision or PR
State and behavior delivered
Checks run / outcomes / evidence reference
Unverified items / blockers / resource changes
Next action and relevant files
```
