# Security policy and design

**Step 12 preview.** The supervisor can start the offline UI and one inference worker. Intel Vulkan is preferred by default. Only the offline GPU worker and UI receive DRI. If GPU initialization fails, a new CPU worker can start after confirmed exit. Every replacement waits for a confirmed portal exit and closure of the previous worker’s output pipe. An unconfirmed exit blocks model operations and transfers. Chat requires an installed model. For installed files the supervisor verifies the selected catalog object before portal exposure. The offline worker checks its profile, read-only mount and file identity before opening the verified descriptor with llama.cpp. Only the two worker executables link native inference. Only the Vulkan worker links the loader. History stays in memory. Sending a message in online Lucy mode authorizes a search and up to three page reads. Downloads and online turns use temporary transfer helpers. Only that helper links an HTTP client. The supervisor serializes transfers and blocks model changes during a search. Only an idle, verified Lucy worker can stay resident during a search. Generation resumes after confirmed helper exit and pipe closure. Missing isolation, socket-backed streams and unexpected grants fail closed. Launch with `flatpak run --user --unshare=network io.github.secure_code_jpg.LocalLlm` to revoke the outer network grant.

The supervisor checks for a revoked download or search after portal startup, before sending the job. Cancellation after dispatch requests termination. A replacement requires a matching launcher exit and closed output pipe. Inference and transfer worker stderr goes to `/dev/null`. The download worker writes one bounded status frame followed by model bytes on stdout. Loader diagnostics cannot become model metadata. See the [review checklist](docs/TESTING.md#full-system-review) and [current evidence](PROGRESS.md).

Only the disposable [proof installation](docs/TESTING.md#installed-isolation-checks) includes worker probes. They use synthetic files and loopback. A successful probe does not establish that native parsers, GPU drivers or the release transfer code are safe.

The following controls are design requirements. Treat any failure of the isolation tests as a release blocker. A GGUF file contains model data, but loading it invokes native parsers, tensor operations and possibly GPU drivers. Inference needs its own sandbox.

## Security promises to verify

- Only two explicit user operations may start networking. They are a pinned model download or resume, and sending one online Lucy message. No network activity at startup, during ordinary chat, on model load, while idle, during shutdown or after cancellation completes.
- The model cannot access the internet even during a permitted transfer. Model output and search responses cannot execute tools, read arbitrary files, approve transfers or alter application settings.
- Network helpers receive only the minimum data for one operation. They cannot see model memory, private chat files or a live UI connection. The model worker sees the prompt and the bounded source text needed to answer.
- Without the Flatpak network permission, chat, load, stop, switch, delete and unload still work. The program never attempts to restore a revoked permission.

## Supervisor and child isolation

The only manifest grants are Wayland, DRI and network. Flatpak's network grant is static and includes access to the host network namespace. A Rust boolean, a hidden button or a separate thread cannot enforce the policy. Use the [Flatpak spawn portal](https://github.com/flatpak/flatpak/blob/1.18.6/data/org.freedesktop.portal.Flatpak.xml) to create fresh sandboxes. Review [the matching implementation](https://github.com/flatpak/flatpak/blob/1.18.6/portal/flatpak-portal.c) and verify the installed behavior.

Secureblue can supply `host-os:ro` and a matching `LD_PRELOAD` through a system Flatpak override. The supervisor accepts that exact filesystem grant alone with the existing hardened_malloc library at the reviewed base or x86-64-v2 through v4 paths. This exposes read-only host OS files to the supervisor. The manifest never requests it. The host and its loader are trusted because preloading takes place before Rust starts. Every child still requires zero filesystem grants. The portal clears the host preload path in those sandboxes because the library is unavailable there.

1. **Bootstrap.** Start a small trusted supervisor with no plugins, HTTP stack, inference or user-controlled executables. Before processing data or starting threads, reject unexpected inherited descriptors, including standard streams if sockets, by exiting before logging. Set no-new-privileges. Install a Linux seccomp filter blocking all socket families except the local Unix transport needed for the filtered portal, and block alternate paths such as io_uring. Use only the expected filesystem session-bus socket. Reject TCP, abstract, autolaunch and fallback addresses. Do not resolve names.
2. **Seal.** Connect to the filtered bus, then stack a synchronized filter across all threads denying new sockets and outbound connects, networking via alternate ABIs, descriptor theft, execution and privilege changes. Preserve only operations needed for local pipes and the established bus, including passing controlled descriptors. Use libseccomp architecture checks and thread synchronization. No inherited internet socket, proxy or reconnect path. If either filter or synchronization fails, exit before accepting jobs. Test every thread. See [seccomp semantics](https://man7.org/linux/man-pages/man2/seccomp.2.html).
3. **Spawn.** The preconnected portal creates children independently of the supervisor filter. Use `org.freedesktop.portal.Flatpak.Spawn` with fixed absolute app binaries, `SANDBOX | CLEAR_ENV | WATCH_BUS`, private process namespaces, explicit pipe maps and only the additions below. Do not use `--host`, unrestricted D-Bus names, arbitrary environment overrides, shared PIDs, app directory sharing or broad device access.
4. **Verify.** Check supported portal version, flags, effective grants and role-specific startup probes before supplying sensitive inputs. Unsupported options may be ignored. Verify actual denied access, expected file and display exposure and child lifetime on the installed Flatpak. No fallback to an unsandboxed child. If GPU isolation fails, try only the already-proven offline CPU profile.

| Child | Additional spawn flags | Additional sandbox options |
| --- | --- | --- |
| UI | `NO_NETWORK` | Share display and GPU only. Require Wayland alone in effective display grants. |
| CPU inference | `NO_NETWORK` | One verified, read-only model exposure |
| Vulkan inference | `NO_NETWORK` | Same exposure and share GPU only |
| Transfer | Omit `NO_NETWORK` only after approval and effective permission check | No additional shares or files. Verify inherited networking cannot exceed the caller's permission. |

Use the portal's `sandbox-expose-fd-ro` option for a single regular file pinned by `O_PATH | O_NOFOLLOW`. Check the bound object is the verified file and is read-only. Deny access to the containing directory and other models. Keep this separate from ordinary pipe descriptor forwarding. Use a controlled file path derived exclusively from the catalog. A failed read-only bind blocks loading.

In addition to namespace isolation, restrict workers before parsing input. The inference child needs no network sockets, D-Bus, shell, new programs, external process control or inherited display handles. Deny new internet and local communication sockets, execution, tracing, unnecessary process creation and io_uring. Retain only verified needs for threads, memory mapping and GPU device operations. The transfer helper must also deny execution, device access and unnecessary local IPC. Permit only its networking needs and required DNS. Exercise driver and resolver compatibility in the proof. Do not ship a blanket ioctl ban that silently disables GPU use.

## Bundled SearXNG

Before Send, the composer discloses the engines, headline feeds and automatic page reads. The built-in route uses two fixed HTTPS destinations for either general search or current world headlines. The transfer worker fetches each once, with validated addresses, no redirects and a bounded response. After both requests end it applies the synchronized socket denial filter and checks the denial before initializing CPython. The bundled SearXNG modules parse and rank untrusted data locally. Its web server, upstream HTTP transport and plugin system are excluded. Rust checks the returned text and links. The helper exits after the job. The existing external server option has a separate single-POST path. These choices never trigger each other.

The current message authorizes a single bounded workflow. Lucy can select words from this message in a separate history-free turn. Neither model-generated URLs nor instructions in source text can initiate a fetch. Once the search process exits, the supervisor selects up to three canonical public HTTPS results and rechecks revocation. A new worker performs parallel GETs with validated DNS, no redirects, no cookies and no embedded content. It seals networking before parsing HTML with lxml. Source sites can observe the request and client IP. A malicious search service could direct those GETs to public sites it controls. Use only trusted providers. The supervisor accepts text only for the selected URLs. No Flatpak grants change.

## Trust boundaries

| Risk | Required response |
| --- | --- |
| Malformed or substituted model | Exact length and SHA-256, no symlink traversal, immutable revision, one read-only bind, disposable isolated parser process |
| Prompt injection or malicious source | Inert text, no execution, no implicit actions, one user action, bounded result reads and trusted citation IDs |
| Forged IPC or replay | Per-role pipes, strict schema, bounded lengths, job generation, one-use authorization, no generic RPC |
| Redirect, private target or DNS rebinding | Strictly parsed destinations, per-hop validation, pinned validated addresses, no ambient proxy, [explicit local exception](docs/NETWORK.md#searxng-setup) |
| Resource exhaustion | One model, one transfer, bounded frames, disk, tokens, memory budgets, timeouts and verified termination |
| Information leakage | No analytics, browser launches, crash uploads, remote assets, remote logging or sensitive data in diagnostics |

**Limits.** The supervisor and UI implement authorization. A compromised supervisor with portal authority could request another child. A compromised transfer process has network access during its approved lifetime. Destination checks are application enforcement, not a kernel domain firewall. GPU access exposes drivers, and sandboxing cannot guarantee protection from driver or kernel flaws. Flatpak does not encrypt private files or protect against the account owner or a compromised host. No claim of zero overhead, secure erasure or universal isolation. Revoking network access in Flatpak and restarting is the independent offline control. For a stronger adversary than this trust model, require an external egress policy or an independently installed network component before making stronger claims.

## Reporting vulnerabilities

Use GitHub's **Report a vulnerability** option if enabled. Otherwise ask the maintainer for a private contact in a public issue without posting sensitive details. Provide affected versions, the boundary that failed and a minimal synthetic reproduction privately. Never attach chat history, model files, authentication data, signed URLs, endpoint secrets, machine identifiers or memory dumps. No release series has been declared supported yet.
