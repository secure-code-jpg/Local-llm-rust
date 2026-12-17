"""Installed B1 smoke checks. Run in an isolated test session with Wayland."""
import configparser
import os
import re
import signal
import subprocess
import tempfile
import time

APP = "io.github.secure_code_jpg.LocalLlm"
RUN = ["flatpak", "run", "--user", "--unshare=network"]


def check_permissions(metadata):
    config = configparser.ConfigParser(interpolation=None)
    config.read_string(metadata)
    if config["Application"]["name"] != APP or config["Application"]["command"] != "local-llm":
        raise ValueError("Unexpected application ID or command")
    grants = {
        key: set(filter(None, value.split(";")))
        for key, value in config["Context"].items()
        if value
    }
    if grants != {"shared": {"network"}, "sockets": {"wayland"}, "devices": {"dri"}}:
        raise ValueError("Unexpected Flatpak context")
    for section in config.sections():
        if (section.endswith("Bus Policy") or section.startswith("Policy ")) and config[section]:
            raise ValueError("Unexpected bus or policy grant")


def check_no_display():
    result = subprocess.run(
        [*RUN, "--nosocket=wayland", "--env=WAYLAND_DISPLAY=", "--env=DISPLAY=:99", APP],
        timeout=12, capture_output=True, text=True,
    )
    if result.returncode != 1 or "Local LLM requires a Wayland session." not in result.stderr:
        raise RuntimeError("Missing Wayland must fail at the session check")


def presented(trace):
    if f'set_app_id("{APP}")' not in trace:
        return False
    # Match both wl_surface@ID and wl_surface#ID trace styles.
    return bool(re.search(
        r"(wl_surface[@#]\d+)\.attach\(wl_buffer[@#]\d+.*?\1\.commit\(",
        trace, re.DOTALL,
    ))


def check_window():
    # Only retain a temporary client trace. Never print a raw trace in CI.
    with tempfile.TemporaryFile() as trace:
        proc = subprocess.Popen(
            [*RUN, "--env=WAYLAND_DEBUG=client", APP],
            start_new_session=True, stderr=trace, stdout=subprocess.DEVNULL,
        )
        try:
            deadline = time.monotonic() + 30
            while time.monotonic() < deadline:
                if proc.poll() is not None:
                    raise RuntimeError("Wayland preview exited before the smoke test finished")
                data = os.pread(trace.fileno(), 2**20, 0).decode(errors="replace")
                if presented(data):
                    time.sleep(1)
                    if proc.poll() is None:
                        return
                time.sleep(0.1)
            raise RuntimeError("No Wayland app ID and committed window buffer within 30 seconds")
        finally:
            if proc.poll() is None:
                os.killpg(proc.pid, signal.SIGTERM)
                try:
                    proc.wait(timeout=4)
                except subprocess.TimeoutExpired:
                    os.killpg(proc.pid, signal.SIGKILL)
                    proc.wait()


def main():
    info = subprocess.check_output(
        ["flatpak", "info", "--user", "--show-metadata", APP], text=True, timeout=10
    )
    check_permissions(info)
    check_no_display()
    check_window()
    print("B1: metadata, Wayland refusal and offline surface commit passed")


if __name__ == "__main__":
    main()
