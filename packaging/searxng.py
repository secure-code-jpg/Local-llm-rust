"""Stage the pinned, headless SearXNG library for the Freedesktop 26.08 runtime."""
import hashlib
from pathlib import Path
import shutil
import tarfile
import tempfile
import urllib.request
import zipfile

REV = "34c191342322802232b0769e07c3bf5c48e22a93"
SHA = "dc54a3f34ab98f4a37ee3629fcd30920855f160257155ffa691930d9fe7fc5da"
LOCK = Path(__file__).with_name("searxng-wheels.lock")
DEST = Path("native/searxng")


def fetch(url, digest, path):
    with urllib.request.urlopen(url, timeout=60) as response, path.open("xb") as output:
        shutil.copyfileobj(response, output)
    with path.open("rb") as stream:
        if hashlib.file_digest(stream, "sha256").hexdigest() != digest:
            raise ValueError(f"Digest mismatch for {path.name}")


def replace(path, before, after):
    text = path.read_text()
    if text.count(before) != 1:
        raise ValueError(f"Review SearXNG integration in {path}")
    path.write_text(text.replace(before, after))


def stage(source, dest):
    # Ship the real engines, normalizers and ResultContainer. No server, other
    # engines, templates, plugins, CLI, runtime downloads or Python HTTP client.
    sx = dest / "searx"
    sx.mkdir()
    # The settings schema validates both directory paths, even without the UI.
    for folder in ("static", "templates"):
        (sx / folder).mkdir()
        (sx / folder / ".empty").touch()
    shutil.copyfile(Path(__file__).with_name("local_search.py"), dest / "local_search.py")
    shutil.copyfile(Path(__file__).with_name("local_pages.py"), dest / "local_pages.py")
    for module in (
        "__init__ _settings settings_loader settings_defaults exceptions brand sxng_locales "
        "sqlitedb cache utils locales extended_types openmetrics wikidata wikidata_units weather"
    ).split():
        shutil.copyfile(source / "searx" / (module + ".py"), sx / (module + ".py"))
    for folder in ("enginelib", "metrics", "result_types", "data"):
        (sx / folder).mkdir()
        for path in (source / "searx" / folder).glob("*.py"):
            if path.name != "__main__.py":
                shutil.copyfile(path, sx / folder / path.name)
    (sx / "engines").mkdir()
    for name in ("settings.yml", "results.py", "engines/__init__.py", "engines/bing.py",
                 "engines/mwmbl.py", "data/useragents.json", "data/locales.json",
                 "data/engine_traits.json", "data/wikidata_units.json", "data/wikidata_properties.json"):
        shutil.copyfile(source / "searx" / name, sx / name)
    shutil.copyfile(source / "LICENSE", dest / "SearXNG-AGPL-3.0")
    # Local modifications to the AGPL library. Importing the upstream transport
    # starts an event loop and opens sockets. Networking is sealed before import.
    (sx / "version.py").write_text(f'VERSION_TAG = "{REV}"\n')
    (sx / "network.py").write_text(
        'def get(*args, **kwargs):\n    raise PermissionError("offline SearXNG")\npost = get\n'
    )
    replace(sx / "extended_types.py", "from curl_cffi.requests import Response as CurlResponse",
            "CurlResponse = object")
    replace(sx / "metrics/error_recorder.py", "from curl_cffi.requests.exceptions import HTTPError, RequestException",
            "from urllib.error import HTTPError, URLError as RequestException")
    replace(sx / "data/tracker_patterns.py", "from curl_cffi.requests.exceptions import RequestException",
            "from urllib.error import URLError as RequestException")
    cli = sx / "enginelib/__init__.py"
    replace(cli, "import typer\n", "")
    text = cli.read_text()
    cli.write_text(text[:text.index("app = typer.Typer()")] + text[text.index("class EngineCache:"):])
    (dest / "SOURCE.txt").write_text(
        f"SearXNG AGPL-3.0-or-later https://github.com/searxng/searxng/tree/{REV}\n"
        "Modified by Local LLM for offline aggregation on 2026-12-27. See packaging/searxng.py.\n"
    )


def main():
    DEST.mkdir()
    with tempfile.TemporaryDirectory(dir="native") as directory:
        tmp = Path(directory)
        archive = tmp / "source.tar.gz"
        fetch(f"https://codeload.github.com/searxng/searxng/tar.gz/{REV}", SHA, archive)
        with tarfile.open(archive) as tar:
            tar.extractall(tmp, members=(m for m in tar if m.isfile()), filter="data")
        stage(tmp / f"searxng-{REV}", DEST)
        for line in LOCK.read_text().splitlines():
            digest, url = line.split()
            wheel = tmp / url.rsplit("/", 1)[1]
            fetch(url, digest, wheel)
            with zipfile.ZipFile(wheel) as package:
                for name in package.namelist():
                    # Only the invariant locale is used in this headless subset.
                    if name.startswith("babel/locale-data/") and name.endswith(".dat") and name not in (
                        "babel/locale-data/root.dat", "babel/locale-data/en.dat", "babel/locale-data/en_US.dat"
                    ):
                        continue
                    package.extract(name, DEST)
    shutil.copyfile(LOCK, DEST / LOCK.name)


if __name__ == "__main__":
    main()
