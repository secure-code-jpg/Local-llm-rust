# Acceptance suite

These are required tests to implement. No results are implied. Use small synthetic data, deterministic clocks, stub transports and fake workers for routine checks. Use the installed Flatpak for OS behavior. Never loosen the production permission set to make a test pass. Test harnesses and probes must stay out of release binaries.

## Routine checks

After [staging the sources](BUILD.md#build-the-preview), run the checks at the repository root. The installed smoke test requires an isolated Wayland session.

```sh
packaging/check.sh
cargo --config packaging/config.toml tree --workspace --frozen -e features
python3 packaging/verify.py
git diff --check
```

Keep a separate integration suite with real portal, graphics and permission checks. Track unavailable environments as blocked. Apply [build checks](BUILD.md) to both clean and incremental builds. Default CI should contact no inference, model or search provider.

## UI preview checks

Run `packaging/check.sh` after staging dependencies. The keyboard test at 360 × 440 checks tab navigation, draft retention with missing and partial files, a load request for an installed model and cancellation with Esc.

On a disposable CI runner, install the preview and run `packaging/focus.sh` with Sway and wtype available. The test starts its own headless compositor and checks tab navigation before and after switching workspaces. Do not send automation input to a personal session. Verify idle unload with a loaded model separately under L4.

With an empty store, type a draft and press Enter. Check that the draft remains editable and no transfer or reply starts. Open Models and toggle Lock offline in Settings. Unlocking must leave downloads idle.

For a live test only with specific authorization, select Fast → Download. Confirm the visible destination and the supervisor’s verified status. Quit, relaunch with `--unshare=network` and check that Models shows the file on disk and disables Download. Check the exact digest independently against the catalog. Use only synthetic fixtures for default tests.

## Installed isolation checks

Use a fresh disposable account on Linux with a session bus, Wayland and the staged build inputs. Start the bus with the compositor environment available to activated services. The [CI workflow](../.github/workflows/flatpak.yml) shows the Weston setup. Run the following from the repository root after preparation.

```sh
packaging/check.sh
cargo --config packaging/config.toml build --frozen -p supervisor --features proof
packaging/proof.sh target/debug/supervisor
```

The test build uses a separate `io.github.secure_code_jpg.LocalLlm.Proof` installation with the same three grants. It uses synthetic files, loopback listeners on ports 38567 and 8888 and a temporary user override scoped to the proof ID. The driver refuses an existing override. Discard the test account afterward.

The installed checks exercise the real Flatpak portal, not a mock. They test the UI and worker profiles with dummy binaries. For L5 the proof stalls a CPU child that ignores input closure. It runs the production shutdown watchdog and requires a nonzero exit and a closed response pipe before starting a replacement. The proof also cancels a waiting transfer via SpawnSignal and checks its exit and closed byte pipe. A second case launches the real transfer code with a synthetic Lucy state. A controlled local server checks the approved form and headers, sends markup, then stalls a separate approved request. Require a sanitized result, no extra request, and both socket and pipe closure on cancellation. B1 separately checks release UI startup and refusal of direct helper launch. A headless run can verify the DRI grant and deny display access to a GPU worker. Validate device access, driver behavior and actual offload on hardware before enabling Vulkan. No external DNS query, prompt, model or search provider is involved.

## Candidate checks

Use the Flatpak workflow on a clean GitHub-hosted runner. Leave `fast_fixture`, `model_fixture` and `search_fixture` off for normal checks. Select `rebuild` for the two clean compilations. The ordinary PR run builds once. Both paths use the pinned sources, exercise the portal proof, verify checksums and run the installed checks under Weston.

- **B1.** After a clean reinstall, `packaging/verify.py` compares binaries, licenses and desktop assets with the local payload report. It also checks the three grants, direct launch refusal, Vulkan linkage and Wayland behavior.
- **B2.** `packaging/lifecycle.py` refuses an existing profile or installation. It installs an inert prior revision under the same ID, seeds synthetic model and history markers, and upgrades to the real bundle. It forces an abrupt exit with an unfinished write, checks offline restart and verifies that ordinary uninstall retains data. Explicit deletion must remove the profile before a clean reinstall. This covers the Flatpak update path. Future schema changes also need migration checks against the previous shipping version.
- **B3.** Follow [Reproduce the candidate](BUILD.md#reproduce-the-candidate). Compare inputs, payload digests, the active dependency graph and the installed artifact checks. Investigate differences before marking the candidate verified. No weights or user profiles enter the build.

For a separate manual run, select `model_fixture` to download Search and Large through the installed supervisor on the disposable runner. A test client replaces the UI only in the test installation after the candidate is built. Request Vulkan for Lucy, allow CPU fallback, check one loopback form POST against a synthetic server, and require visible output and confirmed unload from each model. This does not exercise an external search engine or establish Intel performance. Neither model enters the artifact.

The offline Flatpak build runs `search::bundled::offline_engines` alone because its process permanently disables networking. The optional `search_fixture` input downloads Lucy, requests Vulkan with CPU fallback, checks the loopback fixture and sends the fixed test query `rust programming language` to Bing and Mwmbl. It also runs a separate Lucy plan for current world headlines, checks dated feeds and at least one page read, then requires a complete answer with a valid citation number. Logs contain counts, timings and status only. External coverage can vary. This check is separate from the Large download.

## Build and containment

| ID | Exercise | Passing result |
| --- | --- | --- |
| B1 | Build with downloads disabled, inspect bundle, run with Wayland, repeat with X11 only | Exactly the three grants, Wayland works, X11-only fails clearly. No missing shared libraries or fallback display. |
| B2 | Install, upgrade, launch offline, delete data, uninstall and reinstall in a disposable user profile | Migration is atomic. Existing models survive an ordinary upgrade. Explicit data removal leaves no recoverable app-managed history in the app store. |
| B3 | Rebuild from clean staged sources, inspect flags, feature trees, native linkage, license notices, SBOM or dependency inventory | Same reviewed inputs. No remote fetches, unrelated GPU backend, unreviewed runtime or packaged secret. Investigate binary differences. |
| S1 | Probe direct IPv4/IPv6 TCP, UDP, DNS, local IPC, proxy settings and alternate I/O from every offline role under normal Flatpak network sharing | No external or host-loopback traffic. Supervisor is sealed on all threads. Inference cannot connect even while a transfer runs. Only intended local IPC survives. |
| S2 | Use synthetic sentinel files in home, app settings, history, sibling model and staging area. Test read, write and descriptor inheritance. Check GPU, Wayland and bus access by role. | Only the [matrix](ARCHITECTURE.md#process-boundaries) is available. Model read-only, siblings hidden. No helper can request another child. |
| S3 | Revoke sharing with `flatpak run --unshare=network` and a persistent override in a disposable profile. Test missing portal, failed filter synchronization and rejected options. | Revoked permission leaves local inference functional. Missing required isolation fails closed before sensitive work. No host escape hatch. |
| S4 | Inject invalid frames and role-confused messages, mismatched IDs, stalled readers, dead children, abrupt parent exit and duplicate launches | No replay, unauthorized grant, orphan, unbounded queue, zombie, silent fallback or second writer. |

Use an independent host-side observer and controlled DNS/HTTP fixtures for negative traffic tests. Correlate process and sandbox IDs, including portal-spawned siblings. A trace of the launcher alone misses children. Test startup, local chat, idle, background, settings edits, cancellation, reconnection and shutdown. Verify both blocked attempts and zero unsolicited traffic. Do not log actual query strings or signed URLs.

## Lifecycle and UI

| ID | Exercise | Passing result |
| --- | --- | --- |
| L1 | Fake time at 0, 119.999, 120 and 121 seconds after idle focus loss | No early exit. Exactly one shutdown at 120. Duplicate loss events never postpone it. |
| L2 | Refocus at 119, lose focus again, start a turn, switch models and deliver old timers and tokens | Timer cancels or restarts appropriately. Old IDs cannot alter new state. Return alone never reloads. |
| L3 | Background while answering for 180 seconds, then finish. Repeat with Stop, query preview and an unrelated download | No interruption of active reply. Unload at 300 seconds in the first case. A preview or download alone never keeps inference resident. |
| L4 | Test minimize, workspace change, visible unfocused window, no repaints, restore, suspend/resume and close on two Wayland compositors when available | One-shot deadline survives hidden rendering. Document fallback behavior. No busy polling or surprise reload. |
| L5 | Stall native generation or shutdown, return mid-teardown, switch and delete | Bounded escalation, confirmed process exit before replacement, no lost chat or dangling file handles. |
| U1 | Keyboard-only operation, resizing, long text, split UTF-8, empty installs, interrupted download, locked offline mode, corrupted settings | Responsive views, stable scrolling, actionable local errors, no accidental Send, download, search or history loss. |

## Artifacts, search and inference

| ID | Exercise | Passing result |
| --- | --- | --- |
| M1 | Validate all catalog entries and offline pointer fixtures. Mutate digest, revision, filename, duplicate ID and size. | Four valid distinct pins. Every malformed case rejected. No live discovery. |
| M2 | Simulate disk full, symlink, traversal, replaced inode, concurrent installation and crash before or after rename | No writes outside the store. Existing good file preserved. Unverified file never reaches native code. |
| M3 | Restart with saving off and on, delete a chat, inspect permissions and logs with synthetic markers | Only opted-in content persists. No KV cache, credentials, raw private logs or cross-chat context. |
| N1 | Explicit tiny valid download followed by byte corruption, wrong length, truncated stream and overflow | Exact bytes and digest required. Bounded memory, no partial activation. |
| N2 | Resume with valid 206, invalid Content-Range, changed validator, 200 and 416 | No accidental append, silent redownload or startup resume. |
| N3 | Exercise unapproved redirects, downgrade, proxy injection, mixed DNS, rebinding, mapped addresses, TLS errors and excess hops | Only reviewed deliveries proceed. Every redirect is rechecked. No credential or signed URL leakage. |
| N4 | Cancel or lock offline during resolution, transfer and hashing. Repeat under network denial. | Child exits, no further traffic or late activation. Previously installed models still work. |
| I1 | Use authorized verified artifacts for all presets with networking revoked | Offline prompt, stream and Stop work with correct templates. No supplemental model downloads. |
| I2 | Boundary-length prompts, cancellation during prefill, end tokens, thinking settings, malformed input and interrupted messages | Output and memory are bounded, valid text rendered, hidden reasoning excluded from history. |
| I3 | Deliberately fail model load and crash a synthetic worker | UI survives, no native handles in UI, no automatic network jobs. |
| G1 | Compare discovered devices, driver selection and real layer placement to activity during inference | GPU telemetry agrees with actual Vulkan work. CPU is correctly labeled. |
| G2 | Inject limited or unknown memory, allocation failure and device loss | No duplicate resident model, retry loop, unsafe overcommit or silent context truncation. |
| G3 | Compare deterministic short tasks on CPU and Vulkan | Correct formatting, stopping and coherent output. Do not require bit-identical floating-point results. |
| W1 | Send ordinary chat, type a draft, cancel planning and send one online Lucy question | No traffic before the online send. Terms from the current question only. One POST or two built-in GETs, then at most three result pages. |
| W2 | Test invalid HTTPS endpoints, private ranges, loopback exception, URL credentials, redirects and endpoint changes | Only approved destinations used. No endpoint rotation, redirect or recursive fetch. |
| W3 | Return hostile snippets, tool instructions, fake citations, tracking images, control characters or HTML | No execution, embedded requests or rendered remote content. Citations come from vetted source IDs. |
| W4 | Test timeout, 403, 429, HTML response, huge JSON, no results and offline search | Bounded failure, clear message, no fallback. Chat remains local. |

### Controlled search capture

With port 8888 free in a disposable environment, run `cargo test --locked -p transfer capture_one_post -- --ignored`. The test binds loopback before calling the production HTTP path with synthetic terms. It checks the form bytes, headers and absence of a second connection for both a hostile JSON response and a 307. Default tests open no search listener. The capture does not exercise the installed portal or real inference. Repeat W1–W4 on the installed build with a controlled server, including Esc and offline lock during a stalled response.

## Performance and release

**P1 — residency.** Measure the warm UI without a model, after load, during decoding and 30 seconds after the unload deadline. Use proportional and private memory across all roles, model mappings, live GPU contexts and actual device allocations. Do not add shared system and GPU counters twice. Repeat ten cycles and alternate Large and Fast. Pass only with zero idle worker processes, no retained model mapping or model GPU context, no progressive memory growth and the UI back near its warmed baseline. Treat idle filesystem page cache separately.

**P2 — idle cost.** In a quiet session measure 60 seconds of foreground idle, background before timeout and background after timeout. Target less than 1% of one CPU core on average when idle and no continuous GPU dispatch, redraw loop, network polls or periodic model reload. Separate compositor activity from the app. Investigate a sustained increase over the model-free baseline.

**P3 — inference cost.** Compare a release worker in its real sandbox with a controlled reference using the same engine, backend, context, thread count, prompt, seed and token count. Keep the same model resident for warm runs. Use at least five repetitions after warm-up. Record median prompt speed, decode rate, time to first token, peak memory and cancellation latency. Measure launch and first cold load separately. Investigate a reproducible warm throughput regression over 5%. These are engineering targets, not measured results.

**R1 — release review.** Verify all rows, repeat the full no-network path after a clean restart and check all four artifact digests independently. Review file access, traffic, failure handling, license notices and artifact contents. Record an evidence reference for each group in [progress](../PROGRESS.md). Publish only sanitized summaries. Do not describe untested isolation or performance as complete.

## Full system review

Run each row first on CPU in Step 12 and again on the installed Step 13 candidate with Intel Vulkan in Step 14. For the second pass repeat the CPU baseline on that same machine. Confirm nonzero GPU layers and correlated Intel device activity before counting any GPU result. Record fallback as a separate outcome. A synthetic worker or software renderer cannot establish GPU behavior.

| Checks | Repeat in both passes |
| --- | --- |
| B1, S1–S4 | Inspect the release build and run the installed proof from the same commit. Test missing portal, denied permissions, malformed and stale frames, stalled pipes, child and parent loss. Observe all roles with networking revoked, then with only controlled transfers. |
| L1–L5, U1 | Use a long synthetic chat, repeated switches across all presets, hidden replies, Stop, idle expiry, suspension, worker loss and restart. Check for late output, lost chat and overlapping processes. |
| M1–M3, N1–N4 | Repeat storage and integrity checks, network loss and interruption during startup, transfer and hashing. Confirm cancellation, safe recovery, no late activation and a clean offline restart. |
| I1–I3, W1–W4 | Use authorized verified models. Exercise the installed UI and a controlled endpoint. Test hostile results, cancellation during DNS and stalled reads, offline lock and no follow-up traffic. |
| P1–P3, G1–G3 | Follow the [performance protocol](#performance-and-release). Record cold launch and load, five warm runs, Stop latency, ten residency cycles and 60-second idle windows. Use simulated limits in Step 12. Repeat the [hardware checks](#intel-hardware-checks) in Step 14, including device loss and bounded fallback. |
| Security and artifacts | Recheck dependency advisories, native and Rust linkage, permissions and generated files. Use synthetic markers to inspect logs, errors and persisted data. Keep raw diagnostics local and record blockers in [progress](../PROGRESS.md). |

CI observes the first committed Wayland buffer at 100 ms intervals. It samples RSS after one second and measures 60 seconds of offline model-free idle CPU for the supervisor and UI, with proportional and private memory where available. This covers only the foreground baseline. The physical checks still need the loaded model, background periods and matched reference. Complete R1 at the end of Step 14.

## CPU reference

For an explicitly authorized live test only, dispatch the Flatpak workflow on a GitHub-hosted runner with `fast_fixture` selected. Ordinary PRs and default dispatches remain model-free. After the installed preview checks, the test replaces the UI with a disposable client of the same private pipes, retaining the packaged supervisor, downloader and CPU worker. The client requests Fast once through the app and waits for verified publication. The host independently checks the installed size and SHA-256 before relaunching with `--unshare=network`. Require ten verified Fast loads with nine explicit unloads and one background eviction. On the last worker, run one warm-up pair and five measured pairs. Stop a long answer on first visible text, then complete a short reply. Report the first load including verification, median time to visible text and completion for the short prompt, and median Stop acknowledgement. The same worker also completes a multi-batch prompt, reuses the entire decoded prefix on a follow-up, then repeats that follow-up from a full reset. Require the same input length and zero reuse on replay. Log aggregate first-token microseconds for the pair. This single comparison checks the optimization. Keep matched throughput under P3 open.

The host samples one minute of background idle before the 120-second deadline and another minute after confirmed exit. Check worker peak RSS, CPU time and per-process memory without printing process identifiers. The UI role in these two samples is the test client. Require the same supervisor to refuse a Fast download while offline. No weights, signed links or response text are published. The keyboard and physical CPU measurements are separate checks.

## Intel hardware checks

Step 10 covers G1–G3 below and the [P1–P3 measurements](#performance-and-release) on a Wayland desktop with Intel integrated graphics. Use the installed preview, an already verified Fast model and networking revoked. Keep device details and raw traces local.

- [ ] **Step 09 · Recovery.** Run L4–L5 and P1–P2 with the installed presets. Include all four, alternating Fast and Large for ten cycles. Leave an active response unfocused for over two minutes. Confirm it finishes, then check the full idle interval without frames, refocus before expiry, suspend across expiry and restore during teardown. Verify that return alone leaves the worker unloaded and the next explicit message rebuilds context. Check private memory, mappings and GPU allocations after exit.

- [ ] **G1 · Placement and activity.** Start on CPU, then unload and enable **Try Intel integrated graphics (Vulkan)** in Settings. Confirm the Intel Vulkan label, nonzero GPU layer count and 2048-token context. Correlate generation with activity from the worker in an Intel GPU monitor. Check that no software renderer is selected. Confirm the window stays responsive, Esc stops output and Unload ends GPU activity.
- [ ] **G2 · Constrained run.** In an isolated test session use a memory limit that forces a smaller fit or refusal. Observe the worker sequence. Require exit before each replacement, at most one smaller Vulkan attempt and at most one CPU attempt. Keep the same model and context. Check missing or unsupported GPU operations and device loss during a reply. The chat must survive without automatic replay. Verify a fresh request on CPU.
- [ ] **G3 · Matched comparison.** Use a fresh chat, the same preset and the same short synthetic prompt on both backends. Compare answer quality, stop behavior, cold load, warm time to first token, throughput and peak shared RAM using P3. Record the actual placement separately from the Intel Vulkan preference.

### Optional Intel cache comparison

Use this only to compare key cache formats for Medium on Intel Vulkan. The Flatpak ships the inference workers without `llama-bench`. The commands download the [upstream Vulkan tools](https://github.com/ggml-org/llama.cpp/releases/tag/b13368) built from the same llama.cpp commit as beta 3. They check both digests and use a temporary offline Flatpak sandbox with GPU access and read-only mounts for the tools and that model file. This is a separate benchmark. It does not change Local LLM or install host packages.

Close Local LLM first so both processes do not compete for shared RAM. Use a consistent power source, preferably plugged in. Run in Bash with Medium already downloaded.

```bash
(
  set -euo pipefail
  model="$HOME/.var/app/io.github.secure_code_jpg.LocalLlm/data/models/Qwen3.5-4B-Q4_K_M.gguf"
  test -f "$model" && test ! -L "$model" || { echo "Missing regular Medium model file"; exit 1; }
  echo "00fe7986ff5f6b463e62455821146049db6f9313603938a70800d1fb69ef11a4  $model" | sha256sum --check
  work=$(mktemp -d "$HOME/.cache/llama-bench.XXXXXXXX")
  trap 'rm -rf -- "$work"' EXIT
  cd "$work"
  curl -q -fLsS --proto '=https' --proto-redir '=https' --max-time 180 \
    https://github.com/ggml-org/llama.cpp/releases/download/b13368/llama-b13368-bin-ubuntu-vulkan-x64.tar.gz -o tools.tar.gz
  echo 'cf3808175fe69d93f2b5283a9585638603cb61a7b4e6bb7e03fc2f8994ebddd5  tools.tar.gz' | sha256sum --check
  tar -xzf tools.tar.gz
  dir="$work/llama-b13368"
  bench=(flatpak run --sandbox --unshare=network --device=dri
         --filesystem="$dir:ro" --filesystem="$model:ro"
         --command="$dir/llama-bench" org.freedesktop.Platform//26.08)
  devices=$("${bench[@]}" --list-devices)
  printf '%s\n' "$devices"
  gpu=$(awk '/^ *Vulkan[0-9]+:.*Intel/ {sub(/:$/, "", $1); print $1; exit}' <<< "$devices")
  [[ $gpu =~ ^Vulkan[0-9]+$ ]] || { echo "No Intel Vulkan device detected"; exit 1; }
  "${bench[@]}" --offline -m "$model" -dev "$gpu" -ngl 99 -t 8 -r 3 \
    -p 0 -n 128 -d 2048 -b 256 -ub 256 -fa auto -ctk f16,q8_0 -ctv f16
)
```

Compare the two `t/s` values and the reported variation. This generates 128 synthetic tokens at depth 2,048 with F16 values. The app uses F16 keys and values. A small difference within the variation is inconclusive. This test excludes the chat UI and cannot diagnose frame pacing.
