//! The approved pair of GETs finishes before the offline SearXNG library starts.
use super::{LIMIT, bounded_body, decode_page, destination, transport_failure};
use local_llm_core::search::{BING, Failure, MWMBL, Outcome};
use pyo3::{prelude::*, types::PyBytes};
use std::time::Duration;
use url::Url;

const XML: &[&str] = &["text/xml", "application/xml", "application/rss+xml"];

enum Engine {
    Bing,
    Mwmbl,
    Bbc,
    Guardian,
}

impl Engine {
    fn request(self, query: &str) -> Result<Vec<u8>, Failure> {
        let (base, key, types): (_, _, &[&str]) = match self {
            Self::Bing => (BING, Some("q"), &["text/html"]),
            Self::Mwmbl => (MWMBL, Some("s"), &["application/json"]),
            Self::Bbc => ("https://feeds.bbci.co.uk/news/world/rss.xml", None, XML),
            Self::Guardian => ("https://www.theguardian.com/world/rss", None, XML),
        };
        let mut target = Url::parse(base).map_err(|_| Failure::Invalid)?;
        if let Some(key) = key {
            target.query_pairs_mut().append_pair(key, query);
        }
        if matches!(self, Self::Bing) {
            target.query_pairs_mut().append_pair("adlt", "moderate");
        }
        let response = destination::search_agent(target.clone())
            .get(target.as_str())
            .config()
            .timeout_global(Some(Duration::from_secs(9)))
            .build()
            .header("user-agent", "SearXNG/2026.12.26")
            .header("accept", types.join(", "))
            .header("accept-encoding", "identity")
            .call()
            .map_err(transport_failure)?;
        bounded_body(response, types, LIMIT).map_err(|reason| match reason {
            Failure::Forbidden => Failure::Http(403),
            Failure::Invalid => Failure::BundledUnavailable,
            other => other,
        })
    }
}

pub(super) fn run(query: &str) -> Outcome {
    // No query or site parameters are sent to fixed headline feeds.
    let news = local_llm_core::research::headlines(query);
    let (first, second) = if news {
        (Engine::Bbc, Engine::Guardian)
    } else {
        (Engine::Bing, Engine::Mwmbl)
    };
    let (left, right) = std::thread::scope(|scope| {
        let other = std::thread::Builder::new().spawn_scoped(scope, || second.request(query));
        let left = first.request(query);
        let right = other
            .ok()
            .and_then(|t| t.join().ok())
            .unwrap_or(Err(Failure::Network));
        (left, right)
    });
    let failure = left
        .as_ref()
        .err()
        .or_else(|| right.as_ref().err())
        .copied();
    if let (Err(reason), Err(_)) = (&left, &right) {
        return Err(*reason);
    }
    // Agents and sockets are dropped and both requests have ended. Deny
    // further networking across all threads before parsing provider data.
    sandbox::seal().map_err(|_| Failure::BundledUnavailable)?;
    let result = rank(news, left.as_deref().ok(), right.as_deref().ok())?;
    match (decode_page(&result), failure) {
        (Err(Failure::Empty), Some(reason)) => Err(reason),
        (outcome, _) => outcome,
    }
}

pub(super) fn init() -> Result<(), Failure> {
    Python::initialize();
    Python::attach(|py| -> PyResult<()> {
        let sys = py.import("sys")?;
        sys.setattr("dont_write_bytecode", true)?;
        sys.getattr("path")?
            .call_method1("insert", (0, "/app/lib/searxng"))?;
        Ok(())
    })
    .map_err(|_| Failure::BundledUnavailable)
}

fn rank(news: bool, left: Option<&[u8]>, right: Option<&[u8]>) -> Result<Vec<u8>, Failure> {
    init()?;
    Python::attach(|py| -> PyResult<Vec<u8>> {
        let library = py.import(if news { "local_pages" } else { "local_search" })?;
        let result = library.call_method1(
            if news { "headlines" } else { "rank" },
            (
                left.map(|data| PyBytes::new(py, data)),
                right.map(|data| PyBytes::new(py, data)),
            ),
        )?;
        let bytes = result.cast::<PyBytes>()?.as_bytes();
        Ok(bytes.to_vec())
    })
    .map_err(|_| Failure::BundledUnavailable)
}

// Stack the real one-way network seal in a dedicated test process only.
#[test]
#[ignore = "requires installed /app/lib/searxng and seals the entire test process"]
fn offline_engines() {
    sandbox::seal().unwrap();
    let bing = br#"<html><body><ol id="b_results"><li class="b_algo"><h2><a href="https://first.example/">First</a></h2><p>one</p></li></ol></body></html>"#;
    let mwmbl = br#"[{"url":"https://second.example/","title":[{"value":"Second"}],"extract":[{"value":"two"}]}]"#;
    let data = rank(false, Some(bing), Some(mwmbl)).unwrap();
    let hits = decode_page(&data).unwrap();
    assert_eq!(hits.len(), 2);
    assert!(hits.iter().any(|hit| hit.snippet == "one"));
    assert!(hits.iter().any(|hit| hit.snippet == "two"));
    let body = br#"<main><p>Only the actual article paragraph is useful to answer this question.</p>
        <p hidden>Never reveal this hidden paragraph to the model.</p>
        <script>fetch('https://tracker.invalid')</script><nav><p>Irrelevant navigation text must be excluded.</p></nav></main>"#;
    assert_eq!(
        super::pages::extract(body).as_deref(),
        Some("Only the actual article paragraph is useful to answer this question.")
    );
    let stale = br#"<rss><channel><item><pubDate>Tue, 02 Jan 2024 12:00:00 GMT</pubDate><title>Old</title><link>https://news.test/</link></item></channel></rss>"#;
    assert!(matches!(
        decode_page(&rank(true, Some(stale), None).unwrap()),
        Err(Failure::Empty)
    ));
    sandbox::probe(sandbox::Role::Sealed).unwrap();
}
