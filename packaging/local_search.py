"""One offline SearXNG aggregation in the sealed Rust transfer worker."""
import json
import os

os.environ["SEARXNG_DISABLE_ETC_SETTINGS"] = "1"
os.environ.pop("SEARXNG_SETTINGS_PATH", None)
from lxml.etree import LxmlError
from searx import metrics, settings
from searx.engines import engines, load_engines
from searx.extended_types import SXNG_Response
from searx.results import ResultContainer

load_engines([engine for engine in settings["engines"] if engine["name"] in ("bing", "mwmbl")])
metrics.initialize(enabled=False)


class Page(SXNG_Response):
    def __init__(self, data):
        self.text = data.decode("utf-8")

    def json(self):
        return json.loads(self.text)[:32]


def rank(bing, mwmbl):
    results = ResultContainer()
    parsed = False
    for name, body in (("bing", bing), ("mwmbl", mwmbl)):
        if body is None:
            continue
        try:
            rows = engines[name].response(Page(body))
            results.extend(name, rows[:32])
            parsed = True
        except (ValueError, KeyError, TypeError, IndexError, AttributeError, LxmlError, RecursionError):
            continue
    if not parsed:
        raise ValueError("No readable engine response")
    # Rust checks URLs, removes markup, deduplicates and caps to five sources.
    hits = [{"title": item.title[:256], "url": item.url, "content": item.content[:768]}
            for item in results.get_ordered_results()[:16]
            if item.title and item.url and len(item.url) <= 1024 and item.content]
    return json.dumps({"results": hits}, ensure_ascii=False).encode("utf-8")
