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
# The runner can supply socket-backed streams. Keep the same clean descriptor
# boundary as the installed window test and report only fixed test milestones.
python3 - <<'PYTHON'
import subprocess
import tempfile

with tempfile.TemporaryFile() as log:
    result = subprocess.run(
        ["flatpak", "run", "--user", "--unshare=network", "io.github.secure_code_jpg.LocalLlm"],
        stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=log,
        close_fds=True, timeout=300,
    )
    log.seek(0)
    data = log.read(65536).splitlines()
    for milestone in (
        b"CPU test received Fast inventory",
        b"Verified Fast loaded in the offline worker",
        b"CPU test observed Stop",
        b"Stop, a second reply and confirmed exit passed",
        b"Offline transfer refused after CPU unload",
    ):
        if milestone not in data:
            raise SystemExit(f"CPU test exit {result.returncode}, missing {milestone.decode()}")
        print(milestone.decode())
    result.check_returncode()
PYTHON
