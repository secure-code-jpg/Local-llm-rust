# Network policy and SearXNG

## Two permitted actions

The default is no traffic. No analytics, crash uploads, connectivity probes, automatic retries, update checks, version lookups, fonts, remote images, model discovery or background searches. Reading or saving the endpoint performs zero network operations. Network availability comes from local policy and [Flatpak metadata](https://docs.flatpak.org/en/latest/flatpak-command-reference.html), never a ping.

| User action | Helper receives | Permitted traffic | End of grant |
| --- | --- | --- | --- |
| Download or Resume on one model | Catalog ID and approved offset on job-specific pipes | One HTTPS artifact transfer and validated delivery redirects | Last byte, failure, timeout or cancellation |
| Send an online Lucy message | Terms from the current message and selected provider, then up to three selected URLs in a fresh process | Two built-in GETs or one external POST, then up to three HTTPS page GETs | Bounded response, failure, timeout or cancellation |

DNS and TLS are allowed solely as needed for that active job. No network job is created on model text alone. A grant is a one-use entry in supervisor memory bound to kind, ID, payload, destination and the current policy generation. Consume the core approval before spawning. Recheck revocation after the portal returns and before sending the job. Revoke it when editing, switching relevant turns, cancelling, locking offline or closing. Do not queue a future network operation. Never persist grants. Only one helper may exist at a time.

Use the [isolated transfer profile](../SECURITY.md). No portal or app data access inside the helper. Stop the child on completion, error or lost parent. Cancel closes the pipes and terminates the child, even during DNS or a blocking read. Do not report a completed cancellation until both the portal exit and output pipe closure are confirmed. Drop late results. Fail closed on loss of supervision.

## SearXNG setup

**Built-in SearXNG** is the default in **Settings → Web search**. It runs on Send without listening on a port. General searches use two fixed engines. Both receive the search terms and see the client IP address. Terms may appear in provider request logs. Bing receives `q` and `adlt=moderate` at `https://www.bing.com/search`. Mwmbl receives `s` at `https://api.mwmbl.org/api/v1/search/`. The requests run concurrently with a 9-second individual timeout. After the transfer process disables networking, SearXNG runs both engine parsers and combines available results with its ResultContainer. There are no additional requests if a provider is unavailable.

**World headlines.** For general requests for news or headlines, the built-in option uses [BBC World](https://feeds.bbci.co.uk/news/world/rss.xml) and [Guardian World](https://www.theguardian.com/world/rss) instead. These fixed GETs carry no query. The sealed parser rejects DTDs, disables entity resolution and keeps items published so far on the current UTC date, alternating publishers. Specific topics and locations use normal web search, which can include older results.

**Optional external server.** Select `http://127.0.0.1:8888/search` for a separately running local instance or supply a trusted HTTPS endpoint. Only that server receives the form POST from the app. The selection lasts for the session.

For a local deployment, bind the service to loopback only. The official [container example](https://docs.searxng.org/admin/installation-docker.html) uses port 8888. Narrow its host mapping to `127.0.0.1:8888:8080` if applicable. Merge the following into the server's existing `settings.yml` under its single `search` key and restart the service.

```yaml
search:
  formats:
    - html
    - json
```

[The Search API](https://docs.searxng.org/dev/search_api.html) supports form POST and JSON. Many public instances disable JSON and return 403. Use an instance the user trusts and is authorized to query. A local server can still pass the query to external engines. Even local search requires Flatpak network sharing to reach the host loopback service.

Selecting Lucy or typing sends nothing. **Send online** and Enter in the online Lucy composer initiate one search. Use **Lock offline** to answer locally. If the local server cannot be reached, check that it is listening on port 8888. A DNS, TLS or HTTP refusal is shown separately. The question returns to the editor on failure.

To check an existing local service without submitting a search, run `curl -q --noproxy '*' -fsS --max-time 3 http://127.0.0.1:8888/healthz`. A successful health check only confirms the server is responding. Check JSON support and upstream engine connectivity separately. Lucy generates answers locally after the helpers exit. The opening waits for the first valid source number. Each later bracketed reference is checked before it appears, even if its digits span several tokens.

### Search flow

1. Sending a message in online Lucy mode starts planning. Only the current question (up to 512 UTF-8 bytes) enters this local 32-token pass. No earlier chat, system settings or source text is included. The UI only accepts words present in this question. If the plan is unsuitable, use the question’s own plain words. No submit action means no DNS or traffic.
2. The supervisor accepts a single bounded request from the UI while verified Lucy is idle. Use the fixed built-in GETs above or one form POST with `q` and `format=json` to the selected SearXNG server. Reject redirects, cookies, ambient proxies, credentials, referrers and compression. Allow 5 seconds to connect and 25 seconds for both network stages combined.
3. Cap each search response at 512 KiB. Require the expected MIME type. Use at most five distinct HTTP(S) sources with canonical URLs up to 1,024 bytes, titles up to 128 bytes and snippets up to 384 bytes. Strip markup, control characters and citation brackets.
4. After EOF and confirmed exit, send the first three eligible HTTPS result URLs to a fresh helper. Use the same public DNS checks and fixed target per connection. GET at most 1 MiB of HTML per page with a 7-second deadline, in parallel. Sites can see your IP and requested URL. Do not follow redirects, links or embedded resources. Seal networking before parsing. Only accept text for the original targets, up to 1,024 bytes each. Label unread results as excerpts.
5. After confirmed exit, give Lucy the question, numbered titles and byte-budgeted source text. No follow-up requests are possible from this generation. The UI checks citation IDs, lists source URLs as plain text and restores the question on search failure. There is no automatic retry or alternative provider.

## Model downloads

The Step 06 helper allows exactly `huggingface.co` and `us.aws.cdn.hf.co`. An authorized route check on 2026-12-18 observed the latter for all four pinned revisions. Unknown routes fail closed. A separate isolated Fast probe streamed 532,517,120 bytes and matched the catalog SHA-256. It discarded the bytes and did not exercise the installed Flatpak.

The downloader distinguishes startup, DNS, connection, TLS, HTTP status, redirect, response validation and interrupted streams. The helper returns only a bounded failure category or status code. Never copy remote error text, signed URLs or loader warnings into the UI.

The helper requires one exact Content-Length, identity encoding and no Transfer-Encoding. Only a strong ETag enables resume. The supervisor stores its SHA-256 fingerprint alongside the pinned catalog digest. It compares both before appending and checks the full model digest before publishing. A stale range or validator needs an explicit restart.

The supervisor accepts only IDs from [the embedded catalog](../catalog/models.json). Construct the initial URL solely from that entry using `https://huggingface.co/{repository}/resolve/{revision}/{filename}`. Use the full 40-character commit ID. Do not call a catalog API, use `main`, accept arbitrary download URLs or upload client data.

- Use GET with identity encoding. Permit at most four manually validated HTTPS redirects. Start from the exact Hub origin. A [separate delivery host](https://huggingface.co/docs/hub/en/models-downloading) may be necessary. During integration record only exact delivery hostnames required by the four verified flows, for example `us.aws.cdn.hf.co` if observed. Pin the reviewed list at build time. No wildcard suffixes. Reject unknown destinations and never print signed queries. Test any new origin before including it.
- Set bounded DNS, connection, idle-read and overall transfer deadlines. Initial policy is 10 seconds to connect, 60 seconds without data and a 2-hour total per attempt. Show progress and permit explicit resume on failure. The supervisor enforces timeouts independently of the HTTP library.
- Check free disk and remaining length. The supervisor writes a private same-filesystem `.part` through a fixed-size buffer. Require the expected status and exact final byte count. Resume only on explicit request for the same catalog digest. Rehash the existing prefix and require a matching 206 and Content-Range. A full 200 response must never be appended. Reject inconsistent validators or offsets and offer restart.
- Hash outside the network process. Stop the helper at transfer end. Verify full SHA-256 and length, sync and atomically publish only on success. Remove corrupt partials, keep a validated previous installation on failure and never resume at startup. Do not activate downloaded code.

## Destination validation

Use one canonical parser and the same validated endpoint for display and transport. Reject credentials, fragments, ambiguous hosts, unexpected ports and endpoint query strings. For user-supplied remote servers accept only an explicit HTTPS DNS origin on port 443 with path `/search`. Allow no local or private remote targets. The sole HTTP exception is the exact numeric local preset, selected deliberately with no redirects or DNS. Do not accept arbitrary local ports. The user must trust the service bound to that port.

Resolve only inside an approved helper. Check all candidate addresses on every hop, including IPv4-mapped IPv6. Reject private, loopback, link-local, multicast, unspecified, reserved, metadata and other non-global destinations outside the exact preset. Connect only to validated results without a second uncontrolled resolution. Retain the original hostname for SNI, certificate and Host verification. Use strict TLS and no environment proxy. Maintain tests for address parsing, mixed results and rebinding. Restrict signed parameters to the approved HTTPS delivery flow.

The connector keeps up to 16 distinct public addresses in resolver order, reserving a place for the other IP family if it appears after the array fills. Check every answer, even those beyond the connection limit. One forbidden address rejects the entire lookup. No fallback resolver or additional destination is used.

For model downloads, a lookup failure means the system resolver did not provide an address in time. A blocked address means the resolver returned a forbidden destination. Both messages identify the affected catalog host. Check local DNS, VPN or filtering rules for that name. Keep the raw addresses and signed links private.

## Enforcing offline mode

An in-app offline lock cancels live transfers and rejects new approvals. It never changes Flatpak permissions. Treat a missing or uncertain OS grant as disabled. For an independent OS block, fully quit, apply the following override and relaunch.

```sh
flatpak override --user --unshare=network io.github.secure_code_jpg.LocalLlm
```

Re-enable only through a deliberate user change to the network permission and restart. Do not reset unrelated overrides. The offline path must pass without DNS, a local search server or a network-dependent startup check.
