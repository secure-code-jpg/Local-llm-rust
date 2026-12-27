//! Read a fixed list from the supervisor. No redirects or recursive resources.
//! Drop every agent and seal networking before parsing any page.
use super::{bounded_body, bundled, destination, plain, transport_failure};
use local_llm_core::search::{self, Failure, Outcome, Source, Targets};
use pyo3::{prelude::*, types::PyBytes};
use std::time::Duration;

fn fetch(raw: &str) -> Result<Vec<u8>, Failure> {
    let url = search::article(raw).ok_or(Failure::Invalid)?;
    let response = destination::search_agent(url)
        .get(raw)
        .config()
        .timeout_global(Some(Duration::from_secs(7)))
        .build()
        .header("user-agent", "LocalLLM/1.0")
        .header("accept", "text/html")
        .header("accept-encoding", "identity")
        .call()
        .map_err(transport_failure)?;
    bounded_body(response, &["text/html"], 1024 * 1024)
}

pub(super) fn extract(body: &[u8]) -> Option<String> {
    let raw = Python::attach(|py| -> PyResult<String> {
        py.import("local_pages")?
            .call_method1("article", (PyBytes::new(py, body),))?
            .extract()
    })
    .ok()?;
    let text = plain(&raw, search::ARTICLE);
    (text.len() >= 64).then_some(text)
}

pub fn read(targets: Targets) -> Outcome {
    let responses = std::thread::scope(|scope| {
        let tasks = targets.map(|target| {
            let url = target?;
            std::thread::Builder::new()
                .spawn_scoped(scope, move || {
                    let body = fetch(&url).ok()?;
                    Some((url, body))
                })
                .ok()
        });
        tasks.map(|task| task?.join().ok().flatten())
    });
    if responses.iter().all(Option::is_none) {
        return Err(Failure::Empty);
    }
    sandbox::seal().map_err(|_| Failure::BundledUnavailable)?;
    bundled::init()?;
    let mut pages = Vec::with_capacity(search::PAGES);
    for (url, body) in responses.into_iter().flatten() {
        if let Some(snippet) = extract(&body) {
            pages.push(Source {
                title: "Page".into(),
                url,
                snippet,
                read: true,
            });
        }
    }
    if pages.is_empty() {
        Err(Failure::Empty)
    } else {
        Ok(pages)
    }
}
