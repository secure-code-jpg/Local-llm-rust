"""Smoke probes for an isolated test user. No traffic beyond IPv4 loopback."""
import socket
import subprocess

APP = "io.github.secure_code_jpg.LocalLlm.Proof"
RUN = ["flatpak", "run", "--user", "--env=HTTP_PROXY=http://127.0.0.1:1"]


def test(online):
    with socket.socket() as listener:
        listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        listener.bind(("127.0.0.1", 38567))
        listener.listen(1)
        listener.settimeout(0.5)
        subprocess.run([*RUN, *([] if online else ["--unshare=network"]), APP],
                       timeout=35, check=True)
        if online:
            with listener.accept()[0] as client:
                client.settimeout(1)
                if client.recv(20) != b"proof":
                    raise RuntimeError("Invalid loopback traffic")
        try:
            listener.accept()[0].close()
        except TimeoutError:
            return
        raise RuntimeError("Unapproved traffic")


test(True)
test(False)
