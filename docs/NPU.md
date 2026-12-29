# Intel AI Boost beta

The optional Linux x86-64 companion targets an Intel NPU around 50 TOPS. The regular Wayland Flatpak keeps Vulkan as its default. Install the companion only for offline NPU chat or the folder agent. Both use the same pinned GGUF files as the Flatpak. No model conversion, internet service, new Flatpak grant or root daemon is required.

## Install and check

Use current Linux with the Intel ivpu kernel driver, firmware, user access to `/dev/accel/accel0`, the [Level Zero loader and Intel NPU user-mode driver](https://github.com/intel/linux-npu-driver/releases), bubblewrap with unprivileged namespaces, libseccomp, libgomp and libstdc++. Driver installation depends on your distribution. The runtime ships with the companion. Keep OS protections enabled. If your policy blocks bubblewrap, the companion will refuse to run.

Download the matching Flatpak, Intel NPU archive and both checksum files from [Local LLM 1.0](https://github.com/secure-code-jpg/Local-llm-rust/releases/tag/v1.0). Close Local LLM. Run these commands in a fresh download directory.

```bash
sha256sum -c LocalLlm-1.0.sha256 &&
sha256sum -c LocalLlm-Intel-NPU-1.0.sha256 &&
flatpak install --user --reinstall --bundle ./LocalLlm-1.0.flatpak &&
tar -xzf LocalLlm-Intel-NPU-1.0.tar.gz &&
./local-llm-npu/install.sh
```

The installer creates a per-user desktop launcher and an inactive systemd unit. It runs a sandboxed device check. To repeat it, run `~/.local/lib/local-llm-npu/local-llm-npu check`. Discovery checks device selection only. Actual model compatibility, latency, watts and sustained operation still need confirmation on physical Intel hardware.

Download **Fast** in the regular app under Models. Open **Local LLM · Intel NPU** and send a short message. On successful load the status line reports Intel AI Boost and the layer count. For **Medium**, download it separately and use the second command.

```bash
~/.local/lib/local-llm-npu/local-llm-npu chat
~/.local/lib/local-llm-npu/local-llm-npu chat medium
```

Only one model is visible in that window. Search and downloads stay in the regular app. The NPU worker requires full layer placement and never retries generation on another backend. The CPU still handles tokenization, sampling, driver work and some supporting operations. The first response can include compilation time.

## Approve a file or folder

The agent is separate from chat. It runs a fixed instruction on each new or changed document. This example approves two dedicated folders under your home directory. Choose private local folders without automation, sync or executable hooks. Put only documents you want processed in the input. Review the settings before starting the service.

```bash
(
  set -euC
  umask 077
  mkdir -p "$HOME/.config/local-llm-npu"
  mkdir -m 700 "$HOME/LLM-Inbox" "$HOME/LLM-Results"
  cat > "$HOME/.config/local-llm-npu/agent.json" <<JSON
{
  "input": "$HOME/LLM-Inbox",
  "results": "$HOME/LLM-Results",
  "instruction": "Summarize this note in three short bullets and list any deadlines."
}
JSON
  printf '%s\n' 'The meeting moved to Thursday. Send the agenda by Wednesday.' > "$HOME/LLM-Inbox/note.txt"
)
~/.local/lib/local-llm-npu/local-llm-npu once
ls "$HOME/LLM-Results"
```

Use an absolute path in the JSON. To approve one file only, set `input` to its full path. The launcher pins the exact file at startup. Restart the service if an editor replaces that file atomically. Folder mode also detects files moved into the folder. Restart after changing the configuration, replacing a selected directory or reinstalling Fast.

- Use a private 0600 configuration, a separate 0700 results directory and a user-owned input without group or world write access. Hidden paths, relative paths, symlinks and overlapping scopes are refused.
- Use up to 128 direct entries. Only owned, single-link, nonempty UTF-8 `.txt` and `.md` files up to 1,280 bytes are processed. No recursion. The instruction can contain up to 256 bytes. Control tokens and oversized documents are skipped. The model context can impose a lower token limit.
- Each job starts without chat history. The worker receives the instruction and text only. It cannot choose a path, execute a command, edit a source or delete a result. Treat reports as untrusted plain text.
- The broker publishes a completed response as a new private `result-<digest>.txt`. Identical text with the same instruction and model shares one result, even after restart. No partial report for a stopped, over-budget or invalid reply. Use a local filesystem supporting unnamed temporary files and hard links. At 512 entries, move old reports yourself before restarting. Moving a report while its input is present allows regeneration.

## Start and stop background work

After checking the one-shot result, enable the service if desired.

```bash
systemctl --user daemon-reload
systemctl --user enable --now local-llm-agent.service
systemctl --user status local-llm-agent.service --no-pager
```

It uses Fast, processes one job at a time, waits for filesystem events and unloads the model after two idle minutes. The user service runs while your user manager is active and the machine is awake. Installation does not enable lingering, prevent sleep or wake a suspended machine. To stop it and revoke future starts, run

```bash
systemctl --user disable --now local-llm-agent.service
```

For diagnostics use `journalctl --user -u local-llm-agent.service -n 20 --no-pager`. If discovery fails, check the device, driver, user permissions and bubblewrap support. Granting the Flatpak all devices will not repair this separate process.
