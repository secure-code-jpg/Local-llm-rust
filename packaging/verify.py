"""Installed B1 smoke checks. Run in an isolated test session with Wayland."""
import configparser
import os
from pathlib import Path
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
    if result.returncode != 1:
        raise RuntimeError(f"Missing Wayland exit status was {result.returncode}")
    if "Local LLM requires a Wayland session." not in result.stderr:
        raise RuntimeError("Missing Wayland must fail at the session check")


def check_direct_launch():
    transfer = subprocess.run(
        ["flatpak", "run", "--user", "--command=local-llm-transfer", APP],
        stdin=subprocess.DEVNULL, capture_output=True, timeout=12,
    )
    if transfer.returncode != 1 or transfer.stdout:
        raise RuntimeError("Transfer must refuse direct launch outside the portal sandbox")
    result = subprocess.run(
        [*RUN, "--command=local-llm-ui", APP],
        timeout=12, capture_output=True, text=True,
    )
    if result.returncode != 1 or "unexpected sandbox mode" not in result.stderr:
        raise RuntimeError("UI must reject direct launch outside the portal sandbox")


def presented(trace):
    if f'set_app_id("{APP}")' not in trace:
        return False
    # Match both wl_surface@ID and wl_surface#ID trace styles.
    return bool(re.search(
        r"(wl_surface[@#]\d+)\.attach\(wl_buffer[@#]\d+.*?\1\.commit\(",
        trace, re.DOTALL,
    ))


def report_ci_baseline():
    # The disposable runner has only one app instance. RSS includes shared pages.
    if os.environ.get("GITHUB_ACTIONS") != "true":
        return
    sample = subprocess.run(
        ["ps", "-C", "local-llm-ui", "-o", "rss="],
        capture_output=True, text=True, timeout=3,
    ).stdout.strip()
    if sample.isdecimal():
        print(f"Headless UI RSS after first frame + 1s: {sample} KiB")


def check_window(run):
    # Only retain a temporary client trace. Never print a raw trace in CI.
    with tempfile.TemporaryFile() as trace:
        proc = subprocess.Popen(
            [*run, "--env=WAYLAND_DEBUG=client", APP],
            start_new_session=True, stderr=trace, stdout=subprocess.DEVNULL,
        )
        try:
            deadline = time.monotonic() + 30
            while time.monotonic() < deadline:
                if proc.poll() is not None:
                    messages = os.pread(trace.fileno(), 2**20, 0)
                    for reason in (b"Window isolation failed", b"isolated window failed",
                                   b"incompatible portal", b"cannot connect to filtered bus",
                                   b"app already running", b"portal rejected spawn",
                                   b"could not open its Wayland window"):
                        if reason in messages:
                            raise RuntimeError(reason.decode())
                    raise RuntimeError(f"Wayland preview exited with status {proc.returncode}")
                data = os.pread(trace.fileno(), 2**20, 0).decode(errors="replace")
                if presented(data):
                    time.sleep(1)
                    if proc.poll() is None:
                        report_ci_baseline()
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
    location = subprocess.check_output(
        ["flatpak", "info", "--user", "--show-location", APP], text=True, timeout=10
    ).strip()
    share = Path(location) / "files/share"
    for asset in (
        share / "applications" / f"{APP}.desktop",
        share / "metainfo" / f"{APP}.metainfo.xml",
        share / "icons/hicolor/scalable/apps" / f"{APP}.svg",
    ):
        if not asset.is_file() or not asset.stat().st_size:
            raise RuntimeError(f"Missing installed asset {asset.name}")
    binaries = share.parent / "bin"
    workers = {"local-llm-cpu", "local-llm-vulkan"}
    if {file.name for file in binaries.iterdir()} != workers | {"local-llm", "local-llm-ui", "local-llm-transfer"}:
        raise RuntimeError("Unexpected release executables")
    for binary in binaries.iterdir():
        deps = subprocess.check_output(["readelf", "-d", binary], timeout=10)
        if (b"libvulkan.so" in deps) != (binary.name == "local-llm-vulkan"):
            raise RuntimeError("Unexpected Vulkan linkage")
    for worker in workers:
        direct = subprocess.run([*RUN, f"--command={worker}", APP], stdin=subprocess.DEVNULL,
                                capture_output=True, timeout=12)
        if direct.returncode != 1 or direct.stdout:
            raise RuntimeError(f"{worker} must refuse direct launch")
    check_no_display()
    check_direct_launch()
    check_window(RUN)
    check_window(["flatpak", "run", "--user"])
    print("B1: metadata, Wayland refusal and offline surface commit passed")


if __name__ == "__main__":
    main()
