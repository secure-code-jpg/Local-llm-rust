"""B2. Only manipulate a brand-new application profile on a disposable runner."""
import os
from pathlib import Path
import subprocess
import tempfile
import time

from verify import APP, RUN, check_window

PROFILE = Path.home() / ".var/app" / APP
BUNDLE = "dist/LocalLlm.flatpak"
MARKER = b"synthetic lifecycle fixture"


def flatpak(*args):
    subprocess.run(["flatpak", *args], check=True, timeout=90)


def installed():
    apps = subprocess.check_output(
        ["flatpak", "list", "--user", "--app", "--columns=application"], text=True, timeout=10
    )
    return APP in apps.split()


def revision():
    return subprocess.check_output(["flatpak", "info", "--user", "--show-commit", APP], timeout=10)


def install(bundle):
    flatpak("install", "--user", "--noninteractive", "--bundle", bundle)


def main():
    if os.environ.get("GITHUB_ACTIONS") != "true" or os.environ.get("RUNNER_ENVIRONMENT") != "github-hosted":
        raise RuntimeError("Lifecycle checks require a disposable GitHub-hosted runner")
    if installed() or os.path.lexists(PROFILE):
        raise RuntimeError("Refusing to touch an existing installation or profile")

    # A different same-ID commit exercises Flatpak's bundle update path.
    # This fixture has no app code, is never run and never enters dist/.
    with tempfile.TemporaryDirectory() as tmp:
        app = Path(tmp) / "app"
        repo = Path(tmp) / "repo"
        old = Path(tmp) / "previous.flatpak"
        flatpak("build-init", app, APP, "org.freedesktop.Sdk", "org.freedesktop.Platform", "26.08")
        (app / "files/previous").write_bytes(MARKER)
        flatpak("build-finish", "--command=true", "--socket=wayland", "--device=dri", "--share=network", app)
        flatpak("build-export", "--timestamp=2025-01-01", repo, app)
        flatpak("build-bundle", repo, old, APP)
        install(old)
        previous = revision()

    os.umask(0o077)
    models = PROFILE / "data/models"
    models.mkdir(parents=True)
    model = models / "Qwen3.5-0.8B-Q4_K_M.gguf"
    model.write_bytes(MARKER)
    model.chmod(0o400)
    history = PROFILE / "data/chats/synthetic.json"
    history.parent.mkdir()
    history.write_bytes(b"{}")
    install(BUNDLE)
    if revision() == previous or model.read_bytes() != MARKER:
        raise RuntimeError("Upgrade did not replace the commit and retain the model")

    pending = models / ".pending-v1"
    check_window(RUN, offline=True, crash_marker=pending)
    for _ in range(50):
        if subprocess.run(["pgrep", "-x", "local-llm|local-llm-ui"],
                          stdout=subprocess.DEVNULL, timeout=3).returncode == 1:
            break
        time.sleep(0.1)
    else:
        raise RuntimeError("App process survived abrupt shutdown")
    if not pending.is_file():
        raise RuntimeError("Missing interrupted write fixture")
    check_window(RUN, offline=True, measure=False)
    if pending.exists() or model.read_bytes() != MARKER:
        raise RuntimeError("Offline restart did not recover the store")

    flatpak("uninstall", "--user", "--noninteractive", APP)
    if installed() or model.read_bytes() != MARKER or history.read_bytes() != b"{}":
        raise RuntimeError("Ordinary uninstall failed to preserve data")
    install(BUNDLE)
    flatpak("uninstall", "--user", "--noninteractive", "--delete-data", APP)
    if installed() or os.path.lexists(PROFILE):
        raise RuntimeError("Explicit data removal failed")
    install(BUNDLE)
    print("B2 passed with upgrade, abrupt exit, offline recovery, removal and clean reinstall")


if __name__ == "__main__":
    main()
