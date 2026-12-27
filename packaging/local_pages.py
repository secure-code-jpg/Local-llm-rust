"""Parse already downloaded bytes only after Rust has sealed the process."""
import json
from datetime import datetime, timezone
from email.utils import parsedate_to_datetime
from itertools import islice, zip_longest

from lxml import etree, html


def _feed(data, publisher, now):
    if not data:
        return []
    parser = etree.XMLParser(resolve_entities=False, load_dtd=False, no_network=True,
                             huge_tree=False, collect_ids=False)
    try:
        root = etree.fromstring(data, parser)
    except (ValueError, etree.LxmlError):
        return []
    if root.getroottree().docinfo.doctype:
        return []
    items = []
    for item in islice(root.iterfind("./channel/item"), 64):
        try:
            published = parsedate_to_datetime(item.findtext("pubDate", "")[:80])
            if published.tzinfo is None:
                continue
            published = published.astimezone(timezone.utc)
        except (ValueError, TypeError, OverflowError):
            continue
        if published > now or published.date() != now.date():
            continue
        title = item.findtext("title", "").strip()
        url = item.findtext("link", "").strip()
        if not title or not url or len(url) > 1024:
            continue
        items.append((published, {
            "title": f"{published:%Y-%m-%d %H:%M} UTC · {publisher} · {title[:256]}",
            "url": url,
            "content": item.findtext("description", "")[:768] or title[:256],
        }))
    items.sort(key=lambda entry: entry[0], reverse=True)
    return [entry for _, entry in items[:8]]


def headlines(bbc, guardian):
    now = datetime.now(timezone.utc)
    pairs = zip_longest(_feed(bbc, "BBC", now), _feed(guardian, "Guardian", now))
    hits = [item for pair in pairs for item in pair if item]
    return json.dumps({"results": hits}, ensure_ascii=False).encode("utf-8")


def article(data):
    parser = html.HTMLParser(no_network=True, huge_tree=False, collect_ids=False,
                             remove_comments=True, remove_pis=True)
    try:
        root = html.fromstring(data, parser=parser)
    except (ValueError, etree.LxmlError):
        return ""
    # Ignore attributes, links and embedded resources. Only extract paragraphs.
    etree.strip_elements(root, "script", "style", "noscript", "template", "form",
                         "iframe", "nav", "aside", "footer", "header", "svg",
                         "button", "dialog", "canvas", "video", "audio", with_tail=False)
    body = root.find(".//article")
    if body is None:
        body = root.find(".//main")
    if body is None:
        body = root
    parts = []
    size = 0
    for node in islice(body.iter("p"), 96):
        if any("hidden" in el.attrib or el.get("aria-hidden") == "true"
               for el in (node, *node.iterancestors())):
            continue
        text = " ".join(node.text_content()[:2048].split())
        if len(text) < 32 or text in parts:
            continue
        parts.append(text)
        size += len(text)
        if size >= 1024:
            break
    return " ".join(parts)[:1024]
