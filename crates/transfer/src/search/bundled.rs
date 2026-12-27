//! The approved pair of GETs finishes before the offline SearXNG library starts.
use super::{decode_page, destination, read_body, transport_failure};
use local_llm_core::search::{BING, Failure, MWMBL, Outcome};
use pyo3::{prelude::*, types::PyBytes};
use std::time::Duration;
use url::Url;

enum Engine {
    Bing,
    Mwmbl,
}

impl Engine {
    fn request(self, query: &str) -> Result<Vec<u8>, Failure> {
        let (base, key, kind) = match self {
            Self::Bing => (BING, "q", "text/html"),
            Self::Mwmbl => (MWMBL, "s", "application/json"),
        };
        let mut target = Url::parse(base).map_err(|_| Failure::Invalid)?;
        target.query_pairs_mut().append_pair(key, query);
        if matches!(self, Self::Bing) {
            target.query_pairs_mut().append_pair("adlt", "moderate");
        }
        let response = destination::search_agent(target.clone())
            .get(target.as_str())
            .config()
            .timeout_global(Some(Duration::from_secs(9)))
            .build()
            .header("user-agent", "SearXNG/2026.12.26")
            .header("accept", kind)
            .header("accept-encoding", "identity")
            .call()
            .map_err(transport_failure)?;
        read_body(response, kind).map_err(|reason| match reason {
            Failure::Forbidden => Failure::Http(403),
            Failure::Invalid => Failure::BundledUnavailable,
            other => other,
        })
    }
}

pub(super) fn run(query: &str) -> Outcome {
    // Both destinations are disclosed before approval. Neither may redirect,
    // start a third request or receive any chat history.
    let (bing, mwmbl) = std::thread::scope(|scope| {
        let other =
            std::thread::Builder::new().spawn_scoped(scope, || Engine::Mwmbl.request(query));
        let bing = Engine::Bing.request(query);
        let mwmbl = other
            .ok()
            .and_then(|t| t.join().ok())
            .unwrap_or(Err(Failure::Network));
        (bing, mwmbl)
    });
    let failure = bing
        .as_ref()
        .err()
        .or_else(|| mwmbl.as_ref().err())
        .copied();
    if let (Err(reason), Err(_)) = (&bing, &mwmbl) {
        return Err(*reason);
    }
    // Agents and sockets are dropped and both requests have ended. Deny
    // further networking across all threads before parsing provider data.
    sandbox::seal().map_err(|_| Failure::BundledUnavailable)?;
    let result = rank(bing.as_deref().ok(), mwmbl.as_deref().ok())?;
    match (decode_page(&result), failure) {
        (Err(Failure::Empty), Some(reason)) => Err(reason),
        (outcome, _) => outcome,
    }
}

fn rank(bing: Option<&[u8]>, mwmbl: Option<&[u8]>) -> Result<Vec<u8>, Failure> {
    Python::initialize();
    Python::attach(|py| -> PyResult<Vec<u8>> {
        let sys = py.import("sys")?;
        sys.setattr("dont_write_bytecode", true)?;
        sys.getattr("path")?
            .call_method1("insert", (0, "/app/lib/searxng"))?;
        let library = py.import("local_search")?;
        let result = library.call_method1(
            "rank",
            (
                bing.map(|data| PyBytes::new(py, data)),
                mwmbl.map(|data| PyBytes::new(py, data)),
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
    let data = rank(Some(bing), Some(mwmbl)).unwrap();
    let hits = decode_page(&data).unwrap();
    assert_eq!(hits.len(), 2);
    assert!(hits.iter().any(|hit| hit.snippet == "one"));
    assert!(hits.iter().any(|hit| hit.snippet == "two"));
    sandbox::probe(sandbox::Role::Sealed).unwrap();
}
