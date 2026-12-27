#!/bin/sh
# Manual workflow input only. Replaces the UI exclusively on a disposable runner.
set -eu
test "${GITHUB_ACTIONS:-}" = true
test "${RUNNER_ENVIRONMENT:-}" = github-hosted
test "${GITHUB_EVENT_NAME:-}" = workflow_dispatch
if [ "${1:-}" = models ]; then
    test "${MODEL_FIXTURE:-}" = true || test "${SEARCH_FIXTURE:-}" = true
    client=model-check
else
    test "${FAST_FIXTURE:-}" = true
    client=cpu-check
fi
app=io.github.secure_code_jpg.LocalLlm
tmp=$(mktemp -d "$RUNNER_TEMP/cpu-check.XXXXXXXX")
models="$HOME/.var/app/$app/data/models"
file="$models/Qwen3.5-0.8B-Q4_K_M.gguf"
test ! -e "$file"
trap 'rm -rf -- "$tmp"' EXIT
cargo --config packaging/config.toml build --frozen -p local-llm --example "$client"
installed=$(flatpak info --user --show-location "$app")
flatpak build-init "$tmp/test" "$app" org.freedesktop.Sdk org.freedesktop.Platform 26.08
install -Dm755 -t "$tmp/test/files/bin" "$installed/files/bin/local-llm" "$installed/files/bin/local-llm-cpu" \
    "$installed/files/bin/local-llm-transfer" "$installed/files/bin/local-llm-vulkan"
if [ "${SEARCH_FIXTURE:-}" = true ] && [ "$client" = model-check ]; then
    mkdir -p "$tmp/test/files/lib"
    cp -r "$installed/files/lib/searxng" "$tmp/test/files/lib/"
fi
install -Dm755 "target/debug/examples/$client" "$tmp/test/files/bin/local-llm-ui"
flatpak build-finish --command=local-llm --socket=wayland --device=dri --share=network "$tmp/test"
flatpak build-export "$tmp/repo" "$tmp/test" >/dev/null
flatpak build-bundle "$tmp/repo" "$tmp/test.flatpak" "$app"
flatpak install --user --noninteractive --reinstall --bundle "$tmp/test.flatpak"
umask 077
if [ "$client" = model-check ]; then
    python3 - <<'PYTHON'
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import threading
sys.path.insert(0, "packaging")
from proof import HTTPServer, SearchFixture
from verify import APP

models = Path.home() / ".var/app" / APP / "data/models"
files = [models / "Lucy.Q4_K_M.gguf", models / "Qwen3.5-9B-Q4_K_M.gguf"]
if any(path.exists() for path in files):
    raise RuntimeError("Model check requires a clean test account")
with HTTPServer(("127.0.0.1", 8888), SearchFixture) as server, tempfile.TemporaryFile() as log:
    server.expected = b"q=test&format=json"
    server.cancel = None
    server.captured = False
    threading.Thread(target=server.handle_request, daemon=True).start()
    try:
        result = subprocess.run(
            ["flatpak", "run", "--user", APP], timeout=1500,
            stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=log,
        )
        for line in os.pread(log.fileno(), 65536, 0).splitlines():
            if re.fullmatch(rb"(?:Checked |Lucy received )[a-zA-Z0-9 ()=,:{}]{1,120}", line):
                print(line.decode())
        if result.returncode or not server.captured:
            raise RuntimeError(f"Model check failed with status {result.returncode}")
    finally:
        for path in files:
            path.unlink(missing_ok=True)
PYTHON
    exit 0
fi
trap 'rm -f -- "$file"; rm -rf -- "$tmp"' EXIT
# Bound the host observations and only print fixed markers or numeric samples.
python3 - "$file" <<'PYTHON'
import hashlib
import os
import re
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, "packaging")
from verify import APP, RUN, idle_sample, report_idle


# Give the supervisor clean standard streams in both launches. The runner
# itself can have socket-backed streams or extra inherited descriptors.
with tempfile.TemporaryFile() as log:
    result = subprocess.run(
        ["flatpak", "run", "--user", APP], timeout=330,
        stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=log,
    )
    output = os.pread(log.fileno(), 65536, 0)
    if result.returncode or b"Fast downloaded and verified by the installed supervisor" not in output.splitlines():
        failure = re.search(rb"Fast download failed: ([A-Za-z0-9()]{1,48})", output)
        reason = failure[1].decode() if failure else f"status {result.returncode}"
        raise RuntimeError(f"Installed Fast download failed: {reason}")

with open(sys.argv[1], "rb") as model:
    if (os.fstat(model.fileno()).st_size != 532517120 or hashlib.file_digest(model, "sha256").hexdigest()
            != "bd258782e35f7f458f8aced1adc053e6e92e89bc735ba3be89d38a06121dc517"):
        raise RuntimeError("Fast fixture mismatch")
print("Installed Fast download verified. Launching with networking revoked.")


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
        wait_for(b"Fast reuse and replay confirmed", 300)
        reuse = re.search(
            rb"^Fast reuse tokens=\d{1,5} warm_us=\d{1,10} replay_us=\d{1,10}$",
            os.pread(log.fileno(), 65536, 0), re.M,
        )
        if not reuse:
            raise RuntimeError("Missing Fast reuse timings")
        print(reuse[0].decode())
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
