# Architecture and user experience

## Process boundaries

One installed Flatpak contains five Rust binaries for four roles. CPU and Vulkan use separate executables. The UI and supervisor stay alive while the window is open. The others start only on demand. The operating system reclaims the engine's address space on exit, even if the native allocator retained pages. No background daemon, listening socket or local HTTP inference API.

```mermaid
flowchart TD
    UI["Wayland UI · offline"] -->|User actions| S["Supervisor · direct sockets blocked"]
    S -->|Status and text| UI
    S -->|Prompt and verified model access| I["Inference · offline"]
    I -->|Tokens and metrics| S
    S -->|One approved job| N["Transfer helper · temporary"]
    N -->|Bounded bytes or snippets| S
    N -->|Download| H["Hugging Face"]
    N -->|Search| X["Engines, news feeds or one SearXNG endpoint"]
    N -->|Read| P["Up to three HTTPS results"]
    S --> D[("Private app storage")]
```

| Role | Lifespan | Permitted access | Must lack |
| --- | --- | --- | --- |
| Supervisor | App session | Private storage, preconnected filtered Flatpak portal, pipes | Direct internet sockets after bootstrap, inference and HTTP libraries |
| UI | App session | Wayland, DRI, supervisor pipes | Network, session bus, model files, online helper handles |
| Inference | One loaded model | One verified read-only GGUF, bounded pipes, DRI only for Vulkan | Network, Wayland, bus, history directory, other models |
| Transfer | One approval | Network if granted, narrow input/output pipes | UI, GPU, bus, application files, model memory, chat transcript |

The supervisor is trusted. It sees user actions, prompts and returned bytes in transit. Its outer Flatpak has the three grants. It must enforce process separation and never interpret chat text as control messages. See [security requirements](../SECURITY.md) for the precise limits of this design.

### Suggested workspace

| Path to create | Responsibility |
| --- | --- |
| `crates/core` | Pure state, bounded data types, protocol, model IDs and tests |
| `crates/supervisor` | Entry point, portal, process ownership, storage, timer, network authorization |
| `crates/ui` | eframe/egui views, input, focus and rendering |
| `crates/inference` | Token loop, templates, worker lifecycle, CPU/Vulkan selection |
| `crates/engine-sys` | Pinned C ABI bindings and safe ownership boundary |
| `crates/transfer` | One download, search or bounded page batch |
| `packaging/` | Flatpak manifest, desktop files, icons and offline sources |
| `tests/` | Small fixtures, installed probes and release checks |

Build distinct binaries to keep HTTP out of inference and native model parsing out of the UI. Share protocol types, not ambient handles. Do not run a second app session against the same writable store.

### Launch sequence

1. Enter through the supervisor. Reject stray descriptors, deny direct internet access immediately and establish only the filtered Flatpak portal connection. Complete the [seal](../SECURITY.md#supervisor-and-child-isolation) before accepting commands. Read local capability metadata without a connection test.
2. Subscribe to portal exits before starting children. Select hard-coded app binaries and a fixed child profile. Provide only required anonymous pipes and explicit read-only file exposure. Use a clean environment, standard runtime GPU/Wayland discovery and the same installed app version.
3. Start the offline UI first. It receives a sanitized settings snapshot and the four installation states. No engine, DNS query, provider probe or automatic resume. The user can always decline a search and continue locally. The supervisor waits on events and at most one model idle deadline.
4. Spawn the worker on Load or Send. Keep native library state inside it. A CPU retry requires the old worker to exit first. On close, revoke any transfer, stop the engine, handle outstanding file writes and acknowledge child exits. Use the portal lifetime watch as a backup.

## Wire contract

Use separate anonymous pipes for each direction and role. Never pass an endpoint that lets inference write to the UI command channel or to the transfer helper. A single supervisor state owner serializes decisions. Dedicated bounded readers can drain pipes while the UI is hidden. Disk writes and hashing must not block cancellation or timers.

- Use a fixed protocol version, monotonically increasing job IDs and worker generations. Start with a four-byte length in network order, followed by a strict UTF-8 JSON message. Reject unknown fields, wrong-direction types, mismatched IDs and oversized frames before allocation. Cap control frames at 64 KiB, prompt frames at 256 KiB and token chunks at 8 KiB. Bound aggregate transcript and queued bytes too.
- Put binary downloads on a separate one-way byte pipe, with fixed-size chunks and an exact remaining-byte ceiling. No weights in JSON. Coalesce stream updates, keep the committed text in one bounded owner and send the UI a fresh snapshot after resume. Never drop stop, cancellation or exit events.
- Treat the sender's pipe as identity. The UI may request model selection, generation, stop, unload, deletion, settings or a reviewed network operation. The engine may report only readiness, metrics, text, query proposals, completion or failure. The transfer helper may report only its job status and bounded data. No message accepts command strings, arbitrary paths or executable templates.
- Render returned text as inert text. Never deserialize assistant text as a UI action. On transport loss, invalid frames, impossible transitions or worker crash, invalidate that generation, stop the child, clean up and display a concise local error. Never retry web access implicitly.

### Step 03 integration contract

[The core library](../crates/core/src/lib.rs) implements decisions only. One owner supplies elapsed monotonic time to `State::apply`, delivers the fixed set of effects before accepting the next event and schedules the current `idle_timer()` and `transfer_timer()`. Return the original timer on wake. A Stop waits for the matching Finished acknowledgement. Shutdown retains the worker slot until the trusted exit event. A switch can hold one replacement request. Never log effects or frame contents.

- Choose the [frame type](../crates/core/src/wire.rs) from the dedicated pipe. Version 1 wraps the direction and message, for example `{"V1":["Ui","Stop"]}`. Reuse caller-owned buffers. Only Send and Run allow prompt-sized frames. Plain tokens borrow the input until the next read. Bind each report to the generation or job associated with its pipe. A child cannot announce its own process exit.
- On decode failure or pipe loss, close that pipe and report worker or transfer failure using its original identity. Treat UI loss as Quit. Deliver exit only on confirmed process death or definitive spawn failure.
- Start offline unless effective permission is verified. Before calling `review`, validate the catalog offset or the exact query and immutable endpoint snapshot under [network policy](NETWORK.md). Replace the review on edit, cancel live work before changing its inputs and require fresh approval. Only Approve can consume a one-use review ID. Check for revocation after portal startup. Dispatch the exact returned job once or discard it. Keep the helper slot until the launcher exits and the output pipe closes.

The portal adapter, real clock, queues, transcript, catalog checks, destination validation and data transport belong to their respective integration steps.

## Idle unload

The **120-second rule applies to every preset**, including Large. Continuous running means an active reply can finish and a foreground model may stay warm. It never exempts idle background models. A selected preset, chat draft or download alone does not count as inference work.

| Event | State and effect |
| --- | --- |
| Start or restore without a model | Stay unloaded. Restore chat and selection only. |
| Explicit Load or Send | Invalidate a stale deadline. Load if needed, then run the requested work. |
| Background while ready and idle | Arm a single deadline for now + 120 seconds. Repeated background events keep the original deadline. |
| Background while loading, generating or processing a search turn | Allow the work to finish or be stopped. Arm only once idle. |
| Focus returns before expiry | Cancel the deadline. No new inference or network operation. |
| Deadline fires | Recheck background, idle, generation and timer ID. Send shutdown once. Ignore stale events. |
| Return while unloading | Finish teardown. A new explicit request may wait until the old process exits. |
| Stop | Cancel the active turn and its search. Keep a usable idle model if safe. Restart the timer if still in the background. |
| Unload now, switch, delete or quit | Cancel relevant work, invalidate results and terminate the old worker before reuse or deletion. |

Use a monotonic one-shot wait in the supervisor, independent of UI repaints. Count 120 seconds from the later of entering background and becoming idle. Prefer a suspend-aware monotonic clock such as Linux `CLOCK_BOOTTIME` with a matching timer. Re-evaluate on wake. Never use wall-clock timestamps or a polling loop. A token, repaint, download update or spurious focus-loss event cannot keep the model alive.

**Wayland limitation.** [xdg-shell](https://wayland.app/protocols/xdg-shell#xdg_toplevel:request:set_minimized) offers a request to minimize without reliable minimized-state feedback. [winit](https://docs.rs/winit/latest/winit/window/struct.Window.html#method.is_minimized) returns `None` on Wayland. Record the app's minimize action, use reliable hidden signals when available and otherwise treat root-window keyboard focus loss as background. Unknown focus at startup alone is insufficient. A positive focus/return event clears the fallback. Keep panels inside one window. A visible unfocused window can therefore unload too.

Start with [eframe's logic hook](https://docs.rs/eframe/latest/eframe/trait.App.html#method.logic) and input events. Test focus delivery with rendering suspended. If eframe suppresses necessary events, use a narrow native event adapter around egui-winit and egui_glow. Do not wake every frame, poll the compositor or add a window-manager permission. Document any compositor with no usable event.

**Teardown.** Cooperatively stop at safe token/batch boundaries. Free the batch, context, model, backend and file handles in ownership order and exit. After a two-second grace period use portal `SpawnSignal` for the tracked job, escalate after one more second if needed and await `SpawnExited`. Never signal a raw host PID. If teardown is unconfirmed, report a blocked state and refuse a second worker. Remove all parent-side model handles and discard stale tokens. GPU driver cleanup may lag. Reclaimable filesystem cache can persist.

## Search boundary

In Lucy’s online mode, Send starts one 32-token local query pass without chat history. The UI validates the suggested words against the current question. It submits a bounded search request with an increasing serial and the worker generation. The supervisor requires idle verified Lucy, checks the serial and offline policy, and consumes one grant. After confirming search helper exit and EOF it may start one fresh transfer worker with up to three HTTPS results. Both stages share the deadline and cancellation serial. Each gets fresh pipes, a job frame up to 4 KiB and a result frame up to 16 KiB. The UI cannot submit a read operation.

Only vetted text for the selected URLs can replace snippets. The UI builds citation links independently, constructs the prompt from this question and bounded source text, then holds the opening text until it sees a complete citation matching the source list. Subsequent text streams directly, with bracketed IDs checked across token boundaries. Invalid and incomplete IDs never appear. Online turns stay visible and are omitted from later inference history. Failed searches restore the draft without automatic retry.

## Session and transfer control

The UI reads the supervisor’s initial model inventory before showing the window. Only present or verified files enable chat. With no installed model, Chat preserves the draft and offers to open Models. No transfer starts automatically. The supervisor owns idle deadlines and the UI relays focus even when paint is skipped. Each session is bounded to 32 turns and each draft to 4,096 UTF-8 bytes at send time.

Settings are session-only. Download, Resume, Restart and Delete file use separate supervisor actions. Endpoint edits are local. Leaving the review discards the editable query. The speaker and prompt never appear in the window title.

The UI pipes carry distinct inference and model management messages. Download requests and snapshots are limited to 1 KiB. The UI drains progress independently of rendering.

The UI appends accepted text immediately. Only the rendered prefix of the newest answer is paced. A monotonic 25 ms interval and a stride sized to drain a burst in ten updates avoid a second text queue. A valid citation is displayed as one unit. A pending display update covers further tokens until the screen catches up. Stop cancels pacing. Switching tabs or hiding the window drops any display lag. Idle eviction still follows focus, while an unfocused visible chat can continue to paint.

The supervisor consumes one approval and binds the job ID to a new set of pipes. The helper receives a catalog enum and offset on stdin. Stdout starts with a single frame of at most 1 KiB carrying a validator or a typed failure. Only success can be followed by raw model bytes. The supervisor reads exactly the frame before streaming the payload and discards stderr. An eight-entry channel carries controls and progress, while model bytes go directly to the disk thread. Cancellation signals only the portal-tracked transfer and waits for its exit. A successful exit and a verified staging file are both required for publication.

## UI contract

- **Chat** — model picker, clear local/search state, message list, editable draft, Send, Stop, Unload now, New and Delete chat. Show loading, streaming, background unload and failure states. Keep scroll position when reading older messages. Enter sends and Shift+Enter inserts a newline. Show tokens/s and actual backend only when known.
- **Models** — four cards with publisher, quantizer, size, purpose, local state and Download, Cancel, Resume, Load, Unload or Delete as appropriate. Confirm deletion and show verification separately from transfer. Never show a partial as installed.
- **Settings** — Intel Vulkan preference, network lock and SearXNG provider selection. Model presets control generation limits and chat stays in memory. Show the background rule and active restrictions.
- Keep a visible destination and cancel action during each transfer. Show “Local only” when locked. Render citations from a trusted source table as selectable URL text. No remote previews or automatic browser launches. Keep errors actionable without logging private material.

Store models under `$XDG_DATA_HOME/models`, optional local transcripts under `$XDG_DATA_HOME/chats` and preferences under `$XDG_CONFIG_HOME` in the supervisor. Default to session-only chat, with explicit opt-in for saving. Use generated IDs, owner-only permissions, bounded versioned files and atomic replacement. Never persist KV caches, signed URLs, approved jobs or chain-of-thought. A new chat clears inference context. History and model deletion are separate actions.

## Supervisor storage · Step 05

The supervisor calls `Store::open` after sealing and uses its single-writer locks. It exclusively locks both existing Flatpak XDG roots. Avoid reopening the data directory for a second lock in the same process. Use `Store::parts` to keep chat operations independent of a model handoff.

Both the supervisor and inference workers use `openat2` with `RESOLVE_NO_SYMLINKS`. If a path under `/home` fails with `ELOOP`, they check whether the top-level link contains exactly `var/home` or `/var/home`. Only then do they retry once under the fixed directory `/var/home` with the same restrictions. Links in the user directory, app storage or model path still fail.

- `$XDG_CONFIG_HOME/private-v1/settings.json` stores the selection and opt-in flag. Missing settings select Medium with saving off. Invalid or unsupported records block history access and preference changes until explicit reset. Disabling saving leaves earlier records intact. Deletion is separate.
- `$XDG_DATA_HOME/chats/<random-id>.json` holds version 1 completed user and visible answer pairs. The supervisor must omit private reasoning, tool state and credentials. Limits are 64 chats, 128 turns and 256 KiB of text per chat, with a 2 MiB encoded ceiling. Exceeding a bound returns an error without evicting another chat.
- `$XDG_DATA_HOME/models/<catalog-filename>` holds complete artifacts only. A single 64 KiB buffer streams the size and SHA-256 checks. Run blocking storage work away from the timer and IPC event loop. For a cancelled transfer the source must return an error. A separate `.part` file can be resumed only with its matching catalog digest and validator fingerprint.
- Private directories use mode 0700, records 0600 and published weights 0400. A same-directory exclusive `.pending-v1` is synced, renamed and followed by directory sync. A restart discards abandoned staging files under the writer lock. A directory sync error after rename leaves durability uncertain. Reopen before deciding which version survived.
- Only `Models::verify` yields a pinned handoff. Check `exposure` immediately before portal spawn and validate the actual read-only binding before parsing. Keep the handoff through confirmed exit so model mutation stays excluded. This library cannot establish the portal binding or worker lifetime by itself.

## Inference workers

The supervisor sends a four-entry inventory without hashing on startup. For an installed model the UI drives the Step 03 state machine and sends versioned load, run, stop and shutdown requests. File management requires an unloaded worker. The offline lock remains available in either mode. The supervisor independently checks generations, one active turn, message sizes and deadlines. A dedicated reader cancels hashing even when the supervisor is busy. Model mutation remains excluded until the portal reports worker exit. A failed or uncertain exit blocks replacement.

Each worker opens the read-only bind at the fixed catalog location, compares the supervisor's inode, device, length and timestamps and gives llama.cpp the open descriptor via procfs. The supervisor rechecks its handoff before relaying readiness. The worker evaluates at most 256 tokens per batch and uses a native atomic abort callback. The inference thread alone owns the model, context and batch. Both the memory estimate and the live graph allow one output row. Intermediate prompt batches only advance the state. Rust selects the first maximum directly from the final logits row without a separate vocabulary-sized candidate array.

Fast, Medium and Large retain at most one context of decoded token IDs (32 KiB maximum) beside the existing model state. The worker validates and tokenizes the next prompt as usual. To skip computation, the complete live sequence must be an exact token prefix of a longer prompt with history, and the position must agree. A partial rewind would leave Qwen's recurrent state inconsistent. Empty history, a mismatch or context trimming triggers a reset. A failed, limited or stopped response cannot seed reuse. Lucy always starts from a reset state. No token IDs leave the worker.

A request carries at most 32 KiB of previous complete visible turns. The tokenizer fits the newest pairs after reserving the full response allowance. A 64 KiB answer ceiling applies in addition to the preset token limit. Partial, failed and stopped turns stay out of future requests.

## Step 09 worker lifetime

The UI sends focus changes tagged with the current generation. A background load also reports the initial focus state. The supervisor arms one absolute Linux `CLOCK_BOOTTIME` timer when a background worker is ready and idle. A single blocking reader created on first use wakes the supervisor on expiry. It holds no worker descriptors. Returning early or starting work disarms the timer. A wake only prompts a check against the current deadline, so a stale wake cannot close a replacement. No UI repaint or timer polling is needed.

On expiry the supervisor tells the UI to enter the closing state and closes the worker input. The same teardown path covers manual unload, switching, failure, fallback and UI loss. Two seconds of grace precede group termination, followed by a kill after another second if needed. Require both the matching portal exit and a hangup on the attempt’s output pipe within six seconds. If confirmation fails, keep the store locked and the conversation readable until the user closes the window. A foreground Send racing expiry is never replayed automatically.

## Step 08 Vulkan fitting

Intel Vulkan is the session default. The initial load selects the fixed offline Vulkan executable and DRI profile. Only an integrated device reported by the ggml Vulkan registry with an Intel description is eligible. The worker supplies an explicit one-device list. CPU uses a separate registry with no Vulkan dependency.

Before mapping weights, llama.cpp simulates model, context (including KV and recurrent state) and compute allocations. The worker counts every buffer against available host memory, with 4 GiB of system headroom, visible process and cgroup limits and 256 MiB for staging. The GPU budget independently caps the device subset with the same staging margin. An unavailable host memory reading blocks loading. If Flatpak hides the cgroup hierarchy, the worker caps the candidate at half of physical RAM before staging and still applies all visible limits. Load failures cross the control channel as fixed error categories and, for a memory refusal, two byte counts. When ggml reports a completely free heap, use at most half because the budget extension may be absent.

Try full placement first, then use bounded metadata-only probes for a smaller fit. Check the estimate again against fresh counters before allocation and compare actual buffers and assigned layers afterward. Count output and the active blocks, excluding unused NextN layers. Run one synthetic token on Vulkan and clear its state before accepting chat. These checks do not establish hardware utilization.

The worker announces its selected count before allocating. A failure at that point allows one new worker capped at half the selected layers and a 128-token batch instead of 256. With no usable device, one selected layer or a failed reduced attempt, try the CPU profile once with its own memory check. Keep the same verified file and context. Each attempt has fresh pipes and a separate identity within the load generation. Cancellation or an unconfirmed exit prevents replacement. After readiness, device loss leaves the partial reply visible and selects CPU for the next explicit request.
