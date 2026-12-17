"""Installed containment probes. Run only in a disposable Linux test account."""
import select
import socket
import subprocess
import time
from pathlib import Path

APP = "io.github.secure_code_jpg.LocalLlm.Proof"
RUN = ["flatpak", "run", "--user", "--env=HTTP_PROXY=http://127.0.0.1:1"]


def traffic(online, *options):
    with socket.socket() as listener:
        listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        listener.bind(("127.0.0.1", 38567))
        listener.listen(1)
        listener.settimeout(0.5)
        subprocess.run([*RUN, *options, APP], timeout=35, check=True)
        if online:
            with listener.accept()[0] as client:
                client.settimeout(1)
                if client.recv(6, socket.MSG_WAITALL) != b"proof":
                    raise RuntimeError("Invalid loopback traffic")
        try:
            listener.accept()[0].close()
        except TimeoutError:
            return
        raise RuntimeError("Unapproved traffic")


def reject(*options, exit_code=1, error=None, stdin=None):
    result = subprocess.run([*RUN, *options, APP], timeout=10, stdin=stdin,
                            stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    if result.returncode != exit_code or (error and error not in result.stderr):
        raise RuntimeError(f"Expected denial for {options}, got status {result.returncode}")


def worker_live():
    return subprocess.run(["pgrep", "-x", "check-cpu"], stdout=subprocess.DEVNULL,
                          timeout=3).returncode == 0


def lifecycle():
    with subprocess.Popen([*RUN, "--env=PROOF_CASE=abrupt", APP],
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE) as parent:
        try:
            if not select.select([parent.stdout], [], [], 15)[0]:
                raise RuntimeError("Timed out waiting for worker")
            if parent.stdout.readline(32) != b"holding\n" or not worker_live():
                raise RuntimeError("No live worker")
            reject(error=b"app already running")
            parent.stdin.write(b"x")
            parent.stdin.flush()
            if parent.wait(timeout=5) != 23:
                raise RuntimeError("Unexpected supervisor exit")
        finally:
            if parent.poll() is None:
                parent.kill()
    for _ in range(50):
        if not worker_live():
            print("Duplicate launch rejected and no orphan after abrupt exit")
            return
        time.sleep(0.1)
    raise RuntimeError("Worker survived parent")


def main():
    override = ["flatpak", "override", "--user"]
    if subprocess.check_output([*override, "--show", APP]).strip():
        raise RuntimeError("Use a fresh proof profile")
    reject("--no-session-bus")
    reject("--nodevice=dri", error=b"unexpected device grants")
    sender, receiver = socket.socketpair()
    with sender, receiver:
        reject(exit_code=77, stdin=receiver)
    traffic(True)
    traffic(False, "--unshare=network")
    lifecycle()
    subprocess.run([*override, "--unshare=network", APP], check=True)
    try:
        traffic(False)
    finally:
        subprocess.run([*override, "--reset", APP], check=True)
    print("Proof passed with normal, one-shot and persistent network settings")


if __name__ == "__main__":
    sentinel = Path.home() / ".local-llm-check-home"
    sentinel.touch(exist_ok=False)
    try:
        main()
    finally:
        sentinel.unlink()
