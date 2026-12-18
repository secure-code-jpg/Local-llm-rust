"""Drive the installed demo only inside the isolated headless Sway session."""
import json
import os
from pathlib import Path
import subprocess
import time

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
    for key, state in [("2", "Models"), ("d", "Downloading"), ("1", "Chat")]:
        subprocess.run(["wtype", "-M", "ctrl", "-k", key, "-m", "ctrl"], check=True, timeout=5)
        wait_title(proc, state)
        if key == "d":
            wait_title(proc, "Models")
    subprocess.run(["wtype", "-d", "40", "Hello", "-s", "300", "-k", "Return"],
                   check=True, timeout=5)
    wait_title(proc, "Streaming")
    wait_title(proc, "Ready")
    subprocess.run(["swaymsg", "workspace", "number", "2"], check=True, timeout=5)
    time.sleep(123)
    subprocess.run(["swaymsg", "workspace", "number", "1"], check=True, timeout=5)
    wait_title(proc, "Unloaded")


if __name__ == "__main__":
    runtime = Path(os.environ["XDG_RUNTIME_DIR"])
    if runtime.parent != Path(os.environ["RUNNER_TEMP"]) or not runtime.name.startswith("focus."):
        raise RuntimeError("Run via the disposable compositor harness")
    with subprocess.Popen(["flatpak", "run", "--user", "--unshare=network", APP],
                          start_new_session=True, stdin=subprocess.DEVNULL,
                          stdout=subprocess.DEVNULL, stderr=subprocess.PIPE) as app:
        try:
            drive(app)
        finally:
            app.terminate()
            try:
                app.wait(timeout=5)
            except subprocess.TimeoutExpired:
                app.kill()
            if app.returncode and app.returncode > 0:
                print(app.stderr.read(512).decode(errors="replace"))
