"""Drive the installed demo only inside the isolated headless Sway session."""
import json
import os
from pathlib import Path
import subprocess
import time
import tempfile

APP = "io.github.secure_code_jpg.LocalLlm"


def window(node):
    if node.get("app_id") == APP:
        return node.get("name")
    for child in node.get("nodes", []) + node.get("floating_nodes", []):
        name = window(child)
        if name:
            return name
    return None


def wait_title(proc, expected):
    for _ in range(120):
        if proc.poll() is not None:
            raise RuntimeError(f"Demo exited with status {proc.returncode}")
        raw = subprocess.check_output(["swaymsg", "-t", "get_tree", "-r"], timeout=3)
        title = window(json.loads(raw))
        if title == f"Local LLM · {expected}":
            print("Observed", expected, flush=True)
            return
        time.sleep(0.1)
    raise RuntimeError(f"Missing demo state {expected}, window present: {bool(title)}")


def drive(proc):
    wait_title(proc, "Chat")
    # Keep one keyboard attached throughout the workspace change. A fresh
    # virtual seat needs time for Wayland keymap and focus events to arrive.
    keys = ["wtype", "-s", "1500"]
    for key, delay in [("2", "1000"), ("d", "5500"), ("1", "800")]:
        keys.extend(["-M", "ctrl", "-s", "120", "-k", key, "-s", "120",
                     "-m", "ctrl", "-s", delay])
    keys.extend(["-d", "60", "Hello", "-s", "400", "-k", "Return", "-s", "150000"])
    with subprocess.Popen(keys) as keyboard:
        try:
            for state in ("Models", "Downloading", "Models", "Chat", "Streaming", "Ready"):
                wait_title(proc, state)
            subprocess.run(["swaymsg", "workspace", "number", "2"], check=True, timeout=5)
            time.sleep(123)
            subprocess.run(["swaymsg", "workspace", "number", "1"], check=True, timeout=5)
            wait_title(proc, "Unloaded")
        finally:
            keyboard.terminate()


if __name__ == "__main__":
    runtime = Path(os.environ["XDG_RUNTIME_DIR"])
    if runtime.parent != Path(os.environ["RUNNER_TEMP"]) or not runtime.name.startswith("focus."):
        raise RuntimeError("Run via the disposable compositor harness")
    with tempfile.TemporaryFile() as trace, subprocess.Popen(
            ["flatpak", "run", "--user", "--unshare=network", "--env=WAYLAND_DEBUG=client", APP],
                          start_new_session=True, stdin=subprocess.DEVNULL,
                          stdout=subprocess.DEVNULL, stderr=trace) as app:
        try:
            drive(app)
        finally:
            app.terminate()
            try:
                app.wait(timeout=5)
            except subprocess.TimeoutExpired:
                app.kill()
            data = os.pread(trace.fileno(), 2**20, 0)
            for event in (b".enter(", b".keymap(", b".modifiers(", b".key(", b".leave("):
                print(event.decode(), data.count(event))
