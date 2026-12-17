# Progress

**Planning complete.** 0 of 12 implementation steps verified. Start with [step 01](PLAN.md#01--establish-the-build).

The starting repository contained a short README and a GPLv3 license. This change adds specifications, reusable agent tasks and model metadata. No binary, CI workflow, model weights, local service, network controls or hardware benchmark ships in this change.

| ID | Work | State | Evidence needed to close |
| --- | --- | --- | --- |
| 01 | Flatpak skeleton | Ready | Offline build, Wayland launch, exact grants |
| 02 | Isolation | Pending | Real portal, socket and file denials |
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

## Evidence so far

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
