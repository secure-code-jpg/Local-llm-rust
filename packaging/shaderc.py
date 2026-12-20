"""Stage the dependencies pinned by the verified llama.cpp source archive."""
import hashlib
import json
from pathlib import Path
import shutil
import sys
import tarfile
import urllib.request

root = Path(sys.argv[1])
sources = json.loads((root / "llama/ggml/src/ggml-vulkan/cmake/shaderc/sources.json").read_text())
for name in ("shaderc", "glslang", "spirv-tools", "spirv-headers"):
    source = sources[name]
    archive = root / (name + ".tar.gz")
    with urllib.request.urlopen(source["url"], timeout=90) as response, archive.open("wb") as out:
        shutil.copyfileobj(response, out)
    with archive.open("rb") as data:
        if hashlib.file_digest(data, "sha256").hexdigest() != source["sha256"]:
            sys.exit(f"Invalid digest for {name}")
    dest = root / "shaderc"
    if name != "shaderc":
        dest = dest / "third_party" / name
    with tarfile.open(archive) as tar:
        tar.extractall(root / "extract", filter="data")
    (tree,) = (root / "extract").iterdir()
    tree.rename(dest)
