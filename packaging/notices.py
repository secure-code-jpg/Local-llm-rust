"""Generate offline source and license notices for the Linux build graph."""
from collections import defaultdict
from pathlib import Path
import subprocess
import tomllib


def output(*args):
    return subprocess.check_output(args, text=True).strip()


def build_notices():
    cargo = ("cargo", "--config", "packaging/config.toml")
    tree = output(*cargo, "tree", "--frozen", "--workspace", "--exclude", "bindings",
                  "--edges", "normal,build", "--prefix", "none", "--format", "{p}")
    active = {tuple(line.split()[:2]) for line in tree.splitlines() if line.strip()}
    lock = tomllib.loads(Path("Cargo.lock").read_text())
    packages = []
    texts = defaultdict(list)

    def include(path, package):
        if path.is_symlink() or not 0 < path.stat().st_size <= 1024 * 1024:
            raise ValueError("Invalid license file")
        texts[path.read_text().strip()].append(f"{package}/{path.name}")

    for item in lock["package"]:
        name, version = item["name"], item["version"]
        if (name, "v" + version) not in active:
            continue
        active.remove((name, "v" + version))
        if "source" not in item:
            continue
        package = f"{name}-{version}"
        root = Path("vendor") / package
        meta = tomllib.loads((root / "Cargo.toml").read_text())["package"]
        license_id = meta["license"]
        packages.append(f"{package}  {license_id}  SHA256 {item['checksum']}")
        files = [p for p in root.iterdir() if p.is_file() and p.name.upper().startswith(
            ("LICENSE", "LICENCE", "COPYING", "NOTICE", "COPYRIGHT"))]
        if not files and "Apache-2.0" not in license_id:
            raise ValueError(f"Missing license for {package}")
        for path in sorted(files):
            include(path, package)
        if name == "epaint_default_fonts":
            for path in sorted((root / "fonts").glob("*.txt")):
                include(path, package + "/fonts")
        if name == "aws-lc-sys":
            include(root / "aws-lc/LICENSE", package + "/aws-lc")

    if active or not packages or not any("Apache License" in text for text in texts):
        raise ValueError("Incomplete Cargo inventory")
    revision = output("git", "rev-parse", "HEAD")
    dirty = output("git", "status", "--porcelain")
    with Path("native/THIRD-PARTY.txt").open("w") as file:
        print("Local LLM · GPL-3.0-only", file=file)
        print("SearXNG · AGPL-3.0-or-later. See /app/lib/searxng for source, modifications, wheel pins and licenses.", file=file)
        print(f"https://github.com/secure-code-jpg/Local-llm-rust/tree/{revision}",
              "(modified tree)" if dirty else "", file=file)
        print("See docs/BUILD.md and packaging/prepare.sh for build instructions and native source pins.", file=file)
        print("Rust build and runtime sources are at https://crates.io/crates/<name>/<version>", file=file)
        print("For crates without a bundled license file, use the Apache-2.0 option below.", file=file)
        print(*sorted(packages), sep="\n", file=file)
        for text, labels in texts.items():
            print("", *labels, "", text, sep="\n", file=file)
    print(f"Recorded {len(packages)} locked Linux dependencies and {len(texts)} distinct notices")


if __name__ == "__main__":
    build_notices()
