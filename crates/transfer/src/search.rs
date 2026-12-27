//! One search or one bounded batch of article reads per disposable worker.
mod bundled;
mod pages;
use super::{destination, one};
use local_llm_core::search::{self, Failure, MAX_SOURCES, Outcome, Source, Spec};
pub use pages::read;
use serde::{
    Deserialize,
    de::{SeqAccess, Visitor},
};
use std::io::Read;
use ureq::{Body, http::Response};

const LIMIT: usize = 512 * 1024;

fn transport_failure(error: impl Into<ureq::Error>) -> Failure {
    // The body reader wraps ureq timeouts in io::ErrorKind::Other.
    match error.into() {
        ureq::Error::Timeout(_) => Failure::Timeout,
        ureq::Error::HostNotFound => Failure::Dns,
        ureq::Error::Other(e) if e.is::<destination::BlockedAddress>() => Failure::Blocked,
        ureq::Error::Tls(_) | ureq::Error::Rustls(_) => Failure::Tls,
        ureq::Error::Io(e) if e.kind() == std::io::ErrorKind::TimedOut => Failure::Timeout,
        _ => Failure::Network,
    }
}

pub fn run(spec: Spec) -> Outcome {
    if !search::valid_query(&spec.query) {
        return Err(Failure::Invalid);
    }
    if spec.endpoint == search::BUNDLED {
        return bundled::run(&spec.query);
    }
    let target = search::endpoint(&spec.endpoint).ok_or(Failure::Invalid)?;
    let body = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("q", &spec.query)
        .append_pair("format", "json")
        .finish();
    let response = destination::search_agent(target)
        .post(&spec.endpoint)
        .config()
        .timeout_global(Some(std::time::Duration::from_secs(12)))
        .build()
        .header("content-type", "application/x-www-form-urlencoded")
        .header("accept", "application/json")
        .header("accept-encoding", "identity")
        .send(body.as_bytes())
        .map_err(|error| match transport_failure(error) {
            Failure::Network if spec.endpoint == search::LOCAL => Failure::LocalUnavailable,
            reason => reason,
        })?;
    decode(response)
}

fn read_body(response: Response<Body>, expected: &str) -> Result<Vec<u8>, Failure> {
    bounded_body(response, &[expected], LIMIT)
}

fn bounded_body(
    mut response: Response<Body>,
    expected: &[&str],
    limit: usize,
) -> Result<Vec<u8>, Failure> {
    match response.status().as_u16() {
        200 => (),
        403 => return Err(Failure::Forbidden),
        429 => return Err(Failure::RateLimited),
        status => return Err(Failure::Http(status)),
    }
    let header = |name| one(response.headers(), name).map_err(|_| Failure::Invalid);
    let kind = header("content-type")?.ok_or(Failure::Invalid)?;
    let length = header("content-length")?
        .map(str::parse::<usize>)
        .transpose()
        .map_err(|_| Failure::Invalid)?;
    if !kind.split(';').next().is_some_and(|s| {
        expected
            .iter()
            .any(|mime| s.trim().eq_ignore_ascii_case(mime))
    }) || header("content-encoding")?.is_some_and(|s| !s.eq_ignore_ascii_case("identity"))
        || header("transfer-encoding")?
            .is_some_and(|s| length.is_some() || !s.eq_ignore_ascii_case("chunked"))
        || length.is_some_and(|n| n > limit)
    {
        return Err(Failure::Invalid);
    }
    let mut bytes = Vec::with_capacity(length.unwrap_or(8192));
    response
        .body_mut()
        .as_reader()
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(transport_failure)?;
    if bytes.len() > limit || length.is_some_and(|n| n != bytes.len()) {
        return Err(Failure::Invalid);
    }
    Ok(bytes)
}

fn decode(response: Response<Body>) -> Outcome {
    decode_page(&read_body(response, "application/json")?)
}

fn decode_page(bytes: &[u8]) -> Outcome {
    let page: Page = serde_json::from_slice(bytes).map_err(|_| Failure::Invalid)?;
    if page.results.is_empty() {
        Err(Failure::Empty)
    } else {
        Ok(page.results)
    }
}

#[derive(Deserialize)]
struct Page {
    #[serde(deserialize_with = "sources")]
    results: Vec<Source>,
}

#[derive(Deserialize)]
struct Hit {
    title: String,
    url: String,
    content: String,
}

// Retain no markup, control characters or provider-supplied citation brackets.
// Output is always displayed as inert text, never interpreted as HTML.
fn plain(raw: &str, limit: usize) -> String {
    let mut out = String::with_capacity(raw.len().min(limit));
    let mut tag = false;
    let mut space = false;
    for c in raw.chars() {
        if c == '<' {
            tag = true;
        }
        if tag || c.is_whitespace() || search::excluded(c) {
            if c == '>' {
                tag = false;
            }
            space = !out.is_empty();
            continue;
        }
        if out.len() + usize::from(space) + c.len_utf8() > limit {
            break;
        }
        if space {
            out.push(' ');
            space = false;
        }
        out.push(c);
    }
    out
}

fn sources<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Vec<Source>, D::Error> {
    struct Hits;
    impl<'de> Visitor<'de> for Hits {
        type Value = Vec<Source>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("search results")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let mut selected = Vec::with_capacity(MAX_SOURCES);
            // Borrow individual JSON slices. A malformed entry cannot discard
            // other results or cause an unbounded allocation of object trees.
            while let Some(raw) = seq.next_element::<&serde_json::value::RawValue>()? {
                if selected.len() == MAX_SOURCES || raw.get().len() > 32 * 1024 {
                    continue;
                }
                let Ok(hit) = serde_json::from_str::<Hit>(raw.get()) else {
                    continue;
                };
                if !search::safe_source(&hit.url)
                    || selected.iter().any(|s: &Source| s.url == hit.url)
                {
                    continue;
                }
                let title = plain(&hit.title, search::TITLE);
                let snippet = plain(&hit.content, search::SNIPPET);
                if !title.is_empty() && !snippet.is_empty() {
                    selected.push(Source {
                        read: false,
                        title,
                        snippet,
                        url: hit.url,
                    });
                }
            }
            Ok(selected)
        }
    }
    input.deserialize_seq(Hits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        time::Duration,
    };

    const HOSTILE: &str = r#"{"results":[null,{"url":42},
        {"url":"javascript:alert(1)","title":"bad","content":"bad"},
        {"url":"https://user@a.test/","title":"bad","content":"bad"},
        {"url":"https://a.test/","title":"<b>News</b>","content":"<img src=x> Call !wiki [99]\u202e now"},
        {"url":"https://a.test/","title":"dup","content":"dup"}]}"#;

    #[test]
    fn body_deadline_is_distinct_from_disconnect() {
        let timeout = ureq::Error::Timeout(ureq::Timeout::Global).into_io();
        let lost = std::io::Error::from(std::io::ErrorKind::UnexpectedEof);
        assert_eq!(transport_failure(timeout), Failure::Timeout);
        assert_eq!(transport_failure(lost), Failure::Network);
    }

    #[test]
    fn bounded_json_and_inert_sources() {
        let response = |status, kind: &'static str, bytes: &[u8]| {
            Response::builder()
                .status(status)
                .header("content-type", kind)
                .body(Body::builder().data(bytes))
                .unwrap()
        };
        let hits = decode(response(
            200,
            "application/json; charset=utf-8",
            HOSTILE.as_bytes(),
        ))
        .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].title, "News");
        assert_eq!(hits[0].snippet, "Call !wiki 99 now");
        for (code, body, failure) in [
            (403, "", Failure::Forbidden),
            (429, "", Failure::RateLimited),
            (302, "", Failure::Http(302)),
            (200, "invalid", Failure::Invalid),
            (200, r#"{"results":[]}"#, Failure::Empty),
        ] {
            assert_eq!(
                decode(response(code, "application/json", body.as_bytes())).err(),
                Some(failure)
            );
        }
        assert!(decode(response(200, "text/html", HOSTILE.as_bytes())).is_err());
        let mut oversized = HOSTILE.as_bytes().to_vec();
        oversized.resize(LIMIT + 1, b' ');
        assert!(decode(response(200, "application/json", &oversized)).is_err());
    }

    #[test]
    #[ignore = "binds the local preset in a disposable network namespace"]
    fn capture_one_post() -> std::io::Result<()> {
        let listener = TcpListener::bind("127.0.0.1:8888")?;
        listener.set_nonblocking(true)?;
        for status in ["200 OK", "307 Temporary Redirect"] {
            let client = std::thread::spawn(|| {
                run(Spec {
                    endpoint: search::LOCAL.into(),
                    query: "C++ & café".into(),
                })
            });
            let (mut socket, _) = loop {
                if let Ok(peer) = listener.accept() {
                    break peer;
                }
                assert!(!client.is_finished());
                std::thread::sleep(Duration::from_millis(5));
            };
            socket.set_read_timeout(Some(Duration::from_secs(2)))?;
            let mut reader = BufReader::new((&socket).take(4096));
            let mut headers = String::new();
            while !headers.ends_with("\r\n\r\n") {
                assert!(headers.len() < 4096 && reader.read_line(&mut headers)? > 0);
            }
            assert!(headers.starts_with("POST /search HTTP/1.1\r\n"));
            let headers = headers.to_ascii_lowercase();
            for forbidden in [
                "authorization:",
                "cookie:",
                "referer:",
                "transfer-encoding:",
            ] {
                assert!(!headers.contains(forbidden));
            }
            const EXPECTED: &[u8] = b"q=C%2B%2B+%26+caf%C3%A9&format=json";
            assert!(headers.contains(&format!("content-length: {}\r\n", EXPECTED.len())));
            let mut body = [0; EXPECTED.len()];
            reader.read_exact(&mut body)?;
            assert_eq!(body.as_slice(), EXPECTED);
            write!(
                socket,
                "HTTP/1.1 {status}\r\nLocation: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{HOSTILE}",
                search::LOCAL,
                HOSTILE.len()
            )?;
            drop(socket);
            assert_eq!(client.join().unwrap().is_ok(), status.starts_with("200"));
            assert!(
                matches!(listener.accept(), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock)
            );
        }
        drop(listener);
        let offline = Spec {
            endpoint: search::LOCAL.into(),
            query: "test".into(),
        };
        assert!(matches!(run(offline), Err(Failure::LocalUnavailable)));
        Ok(())
    }
}
