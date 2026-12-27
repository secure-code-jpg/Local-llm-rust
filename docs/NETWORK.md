# Network policy and SearXNG

## Two permitted actions

The default is no traffic. No analytics, crash uploads, connectivity probes, automatic retries, update checks, version lookups, fonts, remote images, model discovery or implicit searches. Reading or saving the endpoint performs zero network operations. Network availability comes from local policy and [Flatpak metadata](https://docs.flatpak.org/en/latest/flatpak-command-reference.html), never a ping.

| User action | Helper receives | Permitted traffic | End of grant |
| --- | --- | --- | --- |
| Download or Resume on one model | Catalog ID and approved offset on job-specific pipes | One HTTPS artifact transfer and validated delivery redirects | Last byte, failure, timeout or cancellation |
| Confirm Web search in a Lucy turn | Exact displayed query, selected endpoint and request ID | Two fixed HTTPS GETs for built-in search or one POST to the selected external endpoint | Bounded response, failure, timeout or cancellation |

DNS and TLS are allowed solely as needed for that active job. No network job is created on model text alone. A grant is a one-use entry in supervisor memory bound to kind, ID, payload, destination and the current policy generation. Consume the core approval before spawning. Recheck revocation after the portal returns and before sending the job. Revoke it when editing, switching relevant turns, cancelling, locking offline or closing. Do not queue a future network operation. Never persist grants. Only one helper may exist at a time.

Use the [isolated transfer profile](../SECURITY.md). No portal or app data access inside the helper. Stop the child on completion, error or lost parent. Cancel closes the pipes and terminates the child, even during DNS or a blocking read. Do not report a completed cancellation until both the portal exit and output pipe closure are confirmed. Drop late results. Fail closed on loss of supervision.

## SearXNG setup

**Built-in SearXNG** is the default in **Settings → Web search**. It starts only for an approved search and does not listen on a port. One approval allows one request each to the two displayed HTTPS endpoints. Both receive the search terms and see the client IP address. Terms may appear in provider request logs. Bing receives `q` and `adlt=moderate` at `https://www.bing.com/search`. Mwmbl receives `s` at `https://api.mwmbl.org/api/v1/search/`. The requests run concurrently with a 9-second individual timeout. After the transfer process disables networking, SearXNG runs both engine parsers and combines available results with its ResultContainer. There are no additional requests if a provider is unavailable.

**Optional external server.** Select `http://127.0.0.1:8888/search` for a separately running local instance or supply a trusted HTTPS endpoint. Only that server receives the form POST from the app. The selection lasts for the session.

For a local deployment, bind the service to loopback only. The official [container example](https://docs.searxng.org/admin/installation-docker.html) uses port 8888. Narrow its host mapping to `127.0.0.1:8888:8080` if applicable. Merge the following into the server's existing `settings.yml` under its single `search` key and restart the service.

```yaml
search:
  formats:
    - html
    - json
```

[The Search API](https://docs.searxng.org/dev/search_api.html) supports form POST and JSON. Many public instances disable JSON and return 403. Use an instance the user trusts and is authorized to query. A local server can still pass the query to external engines. Even local search requires Flatpak network sharing to reach the host loopback service.

Selecting Lucy alone keeps inference local. **Send locally** and Enter never contact the server. Choose **Web search…** and then **Search once** after review. If the local server cannot be reached, check that it is listening on port 8888. A DNS, TLS or HTTP refusal is shown separately. The question returns to the editor on failure.

To check an existing local service without submitting a search, run `curl -q --noproxy '*' -fsS --max-time 3 http://127.0.0.1:8888/healthz`. A successful health check only confirms the server is responding. Check JSON support and upstream engine connectivity separately. During **Answering from excerpts…**, Lucy is generating locally. The app checks citation numbers before displaying the answer, so a slow CPU may take time to show text.

### Search flow

1. The user selects Lucy and Web search for this turn. Local chat remains the default for every new turn. If Lucy is absent, offer navigation to Models. Never download it from a chat action.
2. The local draft copies only the current question when it already meets the query policy. Otherwise the user enters search words. No inference pass is needed for drafting. Search questions are capped at 2,048 UTF-8 bytes to reserve space for evidence. Exclude prior chat, private prompts, local paths, settings, identifiers and hidden model state. Show the exact final query and all selected destinations together. Warn that the provider sees it. Cancelling before approval means no DNS or requests.
3. Only an explicit **Search once** click grants access. Reject empty input, controls and queries over 512 UTF-8 bytes. Allow letters, numbers, ordinary spaces and the punctuation `? , ' - + &` only. This excludes SearXNG engine overrides, external bangs and URL-fetch syntax. Confirm the edited query again if either it or the endpoint changes. Do not silently rewrite after approval.
4. Use the fixed built-in parameters above or send form-encoded `q` and `format=json` to an external server. Use the URL library for both. Disable redirects, proxy inheritance, cookies, authorization, referrers, compression and retry. Set a 5-second connection limit and 15-second overall deadline. Cap each response at 512 KiB including a streaming check when the length is unknown.
5. Require a successful response with the expected content type. The bundled Bing engine accepts HTML. Mwmbl and external servers require JSON. Select at most five distinct safe HTTP(S) source URLs (1,024 bytes each), plain-text titles (128 bytes) and snippets (384 bytes). Strip markup and control characters, discard malformed entries and never request result URLs, thumbnails or favicons. Never render source HTML. Cap the combined snippets to the available prompt budget.
6. Terminate the helper. Give the local worker numbered excerpts clearly marked as untrusted evidence. Ask for a short answer using those excerpts only. Map valid citation numbers to the original results in the UI. Discard made-up IDs. Show an insufficient-evidence message when needed. Never claim the app read a full page.
7. On an external server 403 explain how to enable JSON. On 429, malformed data, timeouts, network denial or zero results, explain the failure locally. Further searches require a new approval. No HTML scraping or fallback provider.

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
