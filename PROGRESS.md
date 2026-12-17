# Progress

**1 of 12 steps verified.** The Step 01 Flatpak displays a static welcome screen. Next, [prove process isolation with dummy workers](PLAN.md#02--prove-isolation-before-adding-sensitive-inputs) before adding any model, user data or network request.

| ID | Work | State | Evidence needed to close |
| --- | --- | --- | --- |
| 01 | Flatpak skeleton | Verified | [B1 on GitHub Actions](https://github.com/secure-code-jpg/Local-llm-rust/actions/runs/50129920138) |
| 02 | Isolation | Ready | Real portal, socket and file denials |
| 03 | State machine | Pending | Clock and stale-event tests |
| 04 | UI | Pending | Mock flow and compositor tests |
| 05 | Catalog and storage | Pending | Digest, crash and storage tests |
| 06 | Downloads | Pending | Transfer tests and verified artifact |
| 07 | CPU | Pending | Offline inference and cancellation |
| 08 | Vulkan | Pending | Real offload and fallback |
| 09 | Memory recovery | Pending | Background timer, worker exit, repeated measurements |
| 10 | SearXNG | Pending | One-request capture and hostile-result tests |
| 11 | Security and performance | Pending | Review and sanitized measurements |
| 12 | Packaging | Pending | Reproducible install and release checklist |

## Step 01 · 2026-12-17 · [PR #1](https://github.com/secure-code-jpg/Local-llm-rust/pull/1)

- **Checks.** Rustfmt, Clippy with warnings denied, three session tests and desktop, AppStream and feature checks passed. A clean runner staged locked sources and built a release Flatpak with downloads disabled.
- **Installed app.** The desktop launcher, metainfo and icon were installed. The exported grants were exactly Wayland, DRI and network. With network revoked, the app committed a window buffer on headless Weston and refused a missing Wayland session even with DISPLAY set.
- **Baseline.** At `df863880` the bundle was 2,411,240 bytes. The UI process used 132,744 KiB RSS (129.6 MiB, including shared pages) one second after its first observed frame. These measurements are for a headless runner. Hardware acceleration, idle CPU and GPU use, and model memory remain unverified.
- **Dependency review.** Checked the compiled Linux packages against the RustSec advisory database on 2026-12-17. No applicable open advisory was identified in this snapshot. Recheck after any lockfile change. See [build notes](docs/BUILD.md) for the toolchain and dependency scope.
- **Limits.** The preview has no chat, HTTP client, inference or per-process network restrictions. The ordinary launch retains the manifest network grant. Begin step 02 with the [process matrix](docs/ARCHITECTURE.md#process-boundaries) and S1–S4 in [the test plan](docs/TESTING.md).

## Planning notes

- 2026-12-17 · Planning. Inspected upstream release metadata, Flatpak portal flags, engine API, Wayland limitations and Hugging Face file pointers. Recorded four candidate pins totaling 10,061,386,784 bytes. No full model payload was fetched or executed. Verify the pinned bytes before release.
- In step 02, first verify CPU and Vulkan workers operate under the proposed child profiles, the launcher can use its existing portal connection after socket restrictions and the network override cannot be bypassed.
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
