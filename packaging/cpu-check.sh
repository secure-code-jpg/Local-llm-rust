#!/bin/sh
# Manual workflow input only. Replaces the UI exclusively on a disposable runner.
set -eu
test "${GITHUB_ACTIONS:-}" = true
test "${RUNNER_ENVIRONMENT:-}" = github-hosted
test "${GITHUB_EVENT_NAME:-}" = workflow_dispatch
test "${FAST_FIXTURE:-}" = true
app=io.github.secure_code_jpg.LocalLlm
tmp=$(mktemp -d "$RUNNER_TEMP/cpu-check.XXXXXXXX")
models="$HOME/.var/app/$app/data/models"
file="$models/Qwen3.5-0.8B-Q4_K_M.gguf"
test ! -e "$file"
trap 'rm -rf -- "$tmp"' EXIT
cargo --config packaging/config.toml build --frozen -p local-llm --example cpu-check
installed=$(flatpak info --user --show-location "$app")
flatpak build-init "$tmp/test" "$app" org.freedesktop.Sdk org.freedesktop.Platform 26.08
install -Dm755 -t "$tmp/test/files/bin" "$installed/files/bin/local-llm" "$installed/files/bin/local-llm-cpu"
install -Dm755 target/debug/examples/cpu-check "$tmp/test/files/bin/local-llm-ui"
flatpak build-finish --command=local-llm --socket=wayland --device=dri --share=network "$tmp/test"
flatpak build-export "$tmp/repo" "$tmp/test" >/dev/null
flatpak build-bundle "$tmp/repo" "$tmp/test.flatpak" "$app"
flatpak install --user --noninteractive --reinstall --bundle "$tmp/test.flatpak"
umask 077
curl --silent --fail --location --proto '=https' --max-redirs 5 --max-time 300 \
    --max-filesize 532517120 -o "$tmp/model" \
    https://huggingface.co/unsloth/Qwen3.5-0.8B-GGUF/resolve/ed4bdcdbcce9f095bb49e8759176c64e45fa294b/Qwen3.5-0.8B-Q4_K_M.gguf
test "$(stat -c %s "$tmp/model")" = 532517120
echo "bd258782e35f7f458f8aced1adc053e6e92e89bc735ba3be89d38a06121dc517  $tmp/model" | sha256sum --check --status
mkdir -p "$models"
chmod 400 "$tmp/model"
mv -T "$tmp/model" "$file"
trap 'rm -f -- "$file"; rm -rf -- "$tmp"' EXIT
echo 'Fast fixture verified. Launching with networking revoked.'
# Bound the host observations and only print fixed markers or numeric samples.
python3 - <<'PYTHON'
import os
import re
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, "packaging")
from verify import APP, RUN, idle_sample, report_idle


def wait_for(marker, timeout):
    deadline = time.monotonic() + timeout
    while marker not in os.pread(log.fileno(), 65536, 0).splitlines():
        if proc.poll() is not None or time.monotonic() >= deadline:
            raise RuntimeError(f"CPU check missing {marker.decode()}")
        time.sleep(0.25)
    print(marker.decode())


with tempfile.TemporaryFile() as log, subprocess.Popen(
    [*RUN, APP], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=log,
) as proc:
    try:
        wait_for(b"CPU test received Fast inventory", 30)
        wait_for(b"Verified Fast loaded in the offline worker", 180)
        wait_for(b"CPU test observed Stop", 300)
        wait_for(b"Fast background idle", 5)
        metrics = re.search(
            rb"^Fast CPU ms load=\d{1,6} first=\d{1,6} stop=\d{1,6} reply=\d{1,6}$",
            os.pread(log.fileno(), 65536, 0), re.M,
        )
        if not metrics:
            raise RuntimeError("Missing Fast timings")
        print(metrics[0].decode())
        report_idle(proc, "Fast loaded", idle_sample(worker=True))
        wait_for(b"Fast ten exits confirmed", 75)
        report_idle(proc, "Fast unloaded", idle_sample())
        if proc.wait(timeout=15):
            raise RuntimeError("Offline test failed")
        wait_for(b"Offline transfer refused after CPU unload", 1)
    finally:
        if proc.poll() is None:
            proc.kill()
PYTHON
