"""Installed B1 smoke checks. Run in an isolated test session with Wayland."""
import configparser
import hashlib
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


def idle_sample(worker=False):
    # The disposable runner has a single installed app instance. Do not
    # emit PIDs, mappings, command lines or trace contents.
    rows = subprocess.check_output(
        ["ps", "-C", "local-llm,local-llm-ui,local-llm-cpu", "-o", "pid=,comm=,rss="],
        text=True, timeout=3,
    ).splitlines()
    sample = {}
    for row in rows:
        pid, role, rss = row.split()
        proc = Path("/proc") / pid
        fields = (proc / "stat").read_text().rsplit(")", 1)[1].split()
        # Fields 14, 15 and 22 in proc_pid_stat, starting at field 3.
        ticks = int(fields[11]) + int(fields[12])
        memory = f"RSS {rss} KiB"
        if role == "local-llm-cpu":
            peak = re.search(r"^VmHWM:\s+(\d+) kB", (proc / "status").read_text(), re.M)
            if peak:
                memory += f", peak RSS {peak[1]} KiB"
        try:
            values = {}
            for line in (proc / "smaps_rollup").read_text().splitlines():
                key, _, value = line.partition(":")
                if key in {"Pss", "Private_Clean", "Private_Dirty"}:
                    values[key] = int(value.split()[0])
            private = values["Private_Clean"] + values["Private_Dirty"]
            memory += f", PSS {values['Pss']} KiB, private {private} KiB"
        except PermissionError:
            memory += ", mapping counters unavailable"
        sample[role] = ((pid, fields[19]), ticks, memory)
    expected = {"local-llm", "local-llm-ui"}
    if worker:
        expected.add("local-llm-cpu")
    if len(rows) != len(expected) or set(sample) != expected:
        raise RuntimeError("Missing or duplicate installed process")
    return sample


def report_ci_baseline(proc, launch, offline):
    if os.environ.get("GITHUB_ACTIONS") != "true":
        return
    before = idle_sample()
    mode = "offline" if offline else "shared"
    print(f"Headless {mode} observed first buffer in {launch:.2f}s, UI at +1s {before['local-llm-ui'][2]}")
    if offline:
        report_idle(proc, "Headless offline", before)


def report_idle(proc, label, before):
    start = time.monotonic()
    try:
        proc.wait(timeout=60)
    except subprocess.TimeoutExpired:
        pass
    else:
        raise RuntimeError("App exited during idle measurement")
    after = idle_sample(worker="local-llm-cpu" in before)
    elapsed = time.monotonic() - start
    for role, (identity, ticks, memory) in after.items():
        if identity != before[role][0]:
            raise RuntimeError("App process replaced while idle")
        cpu = 100 * (ticks - before[role][1]) / (elapsed * os.sysconf("SC_CLK_TCK"))
        print(f"{label} idle 60s {role} {cpu:.2f}% of one CPU, {memory}")


def check_window(run, *, offline, measure=True, crash_marker=None, npu=False):
    # Only retain a temporary client trace. Never print a raw trace in CI.
    with tempfile.TemporaryFile() as trace:
        start = time.monotonic()
        proc = subprocess.Popen(
            [*run, "--env=WAYLAND_DEBUG=client", APP],
            start_new_session=True, stderr=trace, stdout=subprocess.DEVNULL,
            stdin=subprocess.PIPE if npu else None,
        )
        try:
            if npu:
                # The real offline Flatpak UI with only a synthetic worker greeting.
                frame = b'{"V1":["ToUi",{"Npu":"fast"}]}'
                proc.stdin.write(len(frame).to_bytes(4, "big") + frame)
                proc.stdin.flush()
            deadline = time.monotonic() + 30
            while time.monotonic() < deadline:
                if proc.poll() is not None:
                    messages = os.pread(trace.fileno(), 2**20, 0)
                    for reason in (b"isolated window failed",
                                   b"incompatible portal", b"cannot connect to filtered bus",
                                   b"app already running", b"portal rejected spawn",
                                   b"could not open its Wayland window", b"unexpected sandbox mode",
                                   b"unexpected display environment", b"session address inherited",
                                   b"session bus exposed", b"unexpected device grants",
                                   b"unexpected network or IPC grant", b"unexpected display grants",
                                   b"unexpected filesystem or features", b"Window isolation failed"):
                        if reason in messages:
                            raise RuntimeError(reason.decode())
                    raise RuntimeError(f"Wayland preview exited with status {proc.returncode}")
                data = os.pread(trace.fileno(), 2**20, 0).decode(errors="replace")
                if presented(data):
                    launch = time.monotonic() - start
                    time.sleep(1)
                    if proc.poll() is None:
                        if crash_marker is not None:
                            with crash_marker.open("xb") as file:
                                file.write(b"incomplete")
                            os.killpg(proc.pid, signal.SIGKILL)
                            if proc.wait(timeout=5) == 0:
                                raise RuntimeError("Expected an abrupt exit")
                        elif measure:
                            report_ci_baseline(proc, launch, offline)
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


def check_payload(files):
    # Compare against a freshly built manifest, without trusting paths from it.
    expected = Path("dist/LocalLlm.payload.sha256").read_text().splitlines()
    actual = []
    for name in ("bin", "lib/searxng", "share/licenses/local-llm", "share/icons", "share/applications", "share/metainfo"):
        for path in (files / name).rglob("*"):
            if path.is_file() and not path.is_symlink():
                with path.open("rb") as stream:
                    digest = hashlib.file_digest(stream, "sha256").hexdigest()
                actual.append(f"{digest}  {path.relative_to(files)}")
    if not actual or sorted(actual) != sorted(expected):
        raise RuntimeError("Installed payload differs from the offline build")


def main():
    info = subprocess.check_output(
        ["flatpak", "info", "--user", "--show-metadata", APP], text=True, timeout=10
    )
    check_permissions(info)
    location = subprocess.check_output(
        ["flatpak", "info", "--user", "--show-location", APP], text=True, timeout=10
    ).strip()
    share = Path(location) / "files/share"
    check_payload(share.parent)
    licenses = share / "licenses/local-llm"
    for asset in (
        *(licenses / name for name in ("LICENSE", "THIRD-PARTY.txt", "llama.cpp-MIT", "shaderc", "SearXNG-AGPL-3.0",
                                       "glslang", "spirv-tools", "spirv-headers")),
        share / "applications" / f"{APP}.desktop",
        share / "metainfo" / f"{APP}.metainfo.xml",
        share / "icons/hicolor/scalable/apps" / f"{APP}.svg",
    ):
        if not asset.is_file() or not asset.stat().st_size:
            raise RuntimeError(f"Missing installed asset {asset.name}")
    if (licenses / "THIRD-PARTY.txt").read_bytes() != Path("native/THIRD-PARTY.txt").read_bytes():
        raise RuntimeError("Installed notices differ from the staged inventory")
    for item in share.parent.rglob("*"):
        if item.suffix.lower() in {".gguf", ".safetensors", ".part", ".pem", ".key", ".log"} or item.name == ".env":
            raise RuntimeError("Unexpected private or model artifact")
    binaries = share.parent / "bin"
    workers = {"local-llm-cpu", "local-llm-vulkan"}
    if {file.name for file in binaries.iterdir()} != workers | {"local-llm", "local-llm-ui", "local-llm-transfer"}:
        raise RuntimeError("Unexpected release executables")
    for binary in binaries.iterdir():
        deps = subprocess.check_output(["readelf", "-d", binary], timeout=10)
        if (b"libpython3.14.so" in deps) != (binary.name == "local-llm-transfer"):
            raise RuntimeError("Unexpected SearXNG interpreter linkage")
        if (b"libvulkan.so" in deps) != (binary.name == "local-llm-vulkan"):
            raise RuntimeError("Unexpected Vulkan linkage")
    for worker in workers:
        direct = subprocess.run([*RUN, f"--command={worker}", APP], stdin=subprocess.DEVNULL,
                                capture_output=True, timeout=12)
        if direct.returncode != 1 or direct.stdout:
            raise RuntimeError(f"{worker} must refuse direct launch")
    check_no_display()
    check_direct_launch()
    check_window([*RUN, "--sandbox", "--socket=wayland", "--device=dri",
                  "--clear-env", "--unset-env=DBUS_SESSION_BUS_ADDRESS",
                  "--unset-env=DBUS_SYSTEM_BUS_ADDRESS", "--unset-env=LD_PRELOAD",
                  "--unset-env=DISPLAY", "--env=WAYLAND_DISPLAY=" + os.environ["WAYLAND_DISPLAY"],
                  "--command=local-llm-ui"], offline=True, measure=False, npu=True)
    print("Offline Intel NPU chat surface committed with a synthetic greeting")
    check_window(RUN, offline=True)
    check_window(["flatpak", "run", "--user"], offline=False)
    print("B1: metadata, Wayland refusal and offline surface commit passed")


if __name__ == "__main__":
    main()
