//! Shared policy. No I/O or name resolution, even when editing settings.
use crate::{
    Id,
    wire::{Direction, Message},
};
use serde::{Deserialize, Serialize};
use url::Url;

// Internal selection only. This marker is never accepted as a URL.
pub const BUNDLED: &str = "bundled";
pub const BING: &str = "https://www.bing.com/search";
pub const MWMBL: &str = "https://api.mwmbl.org/api/v1/search/";
pub const LOCAL: &str = "http://127.0.0.1:8888/search";
pub const MAX_SOURCES: usize = 5;
pub const TITLE: usize = 128;
pub const PAGES: usize = 3;
pub const ARTICLE: usize = 1024;
pub type Targets = [Option<String>; PAGES];
pub const SNIPPET: usize = 384;
pub const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(25);

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spec {
    pub endpoint: String,
    pub query: String,
}

impl Spec {
    pub fn valid(&self) -> bool {
        valid_query(&self.query) && (self.endpoint == BUNDLED || endpoint(&self.endpoint).is_some())
    }
}

// Plain search words only. No engine/language prefixes, bangs, URLs,
// percent escapes, invisible formatting or multiline submissions.
pub fn valid_query(q: &str) -> bool {
    q.len() <= 512
        && q.trim() == q
        && q.chars().any(char::is_alphanumeric)
        && q.chars()
            .all(|c| c.is_alphanumeric() || " ?,'-+&".contains(c))
}

fn dns(name: &str) -> bool {
    name.len() <= 253
        && name.contains('.')
        && ![".localhost", ".local", ".internal", ".home.arpa", ".onion"]
            .iter()
            .any(|suffix| name.ends_with(suffix))
        && name.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
}

fn web(raw: &str) -> Option<Url> {
    let url = Url::parse(raw).ok()?;
    // Require canonical serialization, including the absence of empty
    // credentials, dot segments, tabs, whitespace and explicit default ports.
    (url.as_str() == raw
        && matches!(url.scheme(), "https" | "http")
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && url.fragment().is_none()
        && dns(url.domain()?))
    .then_some(url)
}

pub fn endpoint(raw: &str) -> Option<Url> {
    if raw == LOCAL {
        return Url::parse(LOCAL).ok();
    }
    if raw.len() > 512 {
        return None;
    }
    web(raw)
        .filter(|url| url.scheme() == "https" && url.path() == "/search" && url.query().is_none())
}

pub fn safe_source(raw: &str) -> bool {
    raw.len() <= 1024 && web(raw).is_some()
}

/// Only canonical public HTTPS results are candidates. DNS answers undergo
/// a separate check in the connector immediately before the connection.
pub fn article(raw: &str) -> Option<Url> {
    if raw.len() > 1024 {
        return None;
    }
    let url = web(raw)?;
    let host = url.domain()?;
    (url.scheme() == "https"
        && ![".example", ".invalid", ".test", ".arpa", ".lan"]
            .iter()
            .any(|suffix| host.ends_with(suffix)))
    .then_some(url)
}

pub fn excluded(c: char) -> bool {
    c.is_control()
        || matches!(c, '<' | '>' | '[' | ']' | '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub title: String,
    pub url: String,
    pub snippet: String,
    pub read: bool,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub enum Failure {
    Offline,
    Cancelled,
    Forbidden,
    RateLimited,
    Timeout,
    Network,
    LocalUnavailable,
    BundledUnavailable,
    Dns,
    Blocked,
    Tls,
    Http(u16),
    Invalid,
    Empty,
}

pub type Outcome = Result<Vec<Source>, Failure>;

pub fn valid_outcome(result: &Outcome) -> bool {
    let Ok(items) = result else { return true };
    (1..=MAX_SOURCES).contains(&items.len())
        && items.iter().enumerate().all(|(i, s)| {
            let plain = |text: &str, max| {
                text.len() <= max && !text.trim().is_empty() && !text.contains(excluded)
            };
            plain(&s.title, TITLE)
                && plain(&s.snippet, if s.read { ARTICLE } else { SNIPPET })
                && (!s.read || article(&s.url).is_some())
                && safe_source(&s.url)
                && !items[..i].iter().any(|prior| prior.url == s.url)
        })
}

#[derive(Serialize, Deserialize)]
pub struct Report(pub Id, pub Outcome);
impl Message for Report {
    const DIRECTION: Direction = Direction::SearchResults;
    const MAX: usize = 16 * 1024;
    fn valid(&self, _: usize) -> bool {
        valid_outcome(&self.1)
    }
}

#[test]
fn single_canonical_destination_and_plain_query() {
    assert!(endpoint(LOCAL).is_some());
    assert!(endpoint("https://search.example.org/search").is_some());
    for bad in [
        "http://localhost:8888/search",
        "http://127.0.0.1:8889/search",
        "https://127.1/search",
        "https://[::1]/search",
        "https://user@a.test/search",
        "https://a.test:8080/search",
        "https://a.test/search?",
        "https://a.test/search#",
        "https://a.test/../search",
        "https://a.test./search",
        "https://name.local/search",
    ] {
        assert!(endpoint(bad).is_none());
    }
    assert!(article("https://news.org/story").is_some());
    for bad in [
        LOCAL,
        "http://news.org/story",
        "https://127.0.0.1/",
        "https://[::1]/",
        "https://secret@news.org/",
        "https://example.local/",
        "https://news.org:8443/",
        "https://news.org/#frag",
        "https://source.example/",
    ] {
        assert!(article(bad).is_none());
    }
    assert!(valid_query("C++ & Rust café?"));
    for bad in [
        "",
        " ",
        "a\tb",
        "x\u{202e}",
        "!wiki a",
        "!!g a",
        "x :de",
        "https://example.org",
        "site:example.org",
        "a%21",
        &"é".repeat(257),
    ] {
        assert!(!valid_query(bad));
    }
}
