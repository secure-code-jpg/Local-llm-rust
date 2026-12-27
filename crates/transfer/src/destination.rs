//! The URL passed to TLS keeps the reviewed hostname. Only the connector gets
//! the validated addresses. Never hand it an unvalidated fallback resolver.
use local_llm_core::downloads::DownloadHost;
use std::{
    net::{IpAddr, SocketAddr, ToSocketAddrs},
    sync::mpsc::{RecvTimeoutError, sync_channel},
    time::Duration,
};
use ureq::{
    Agent, Error,
    config::Config,
    http::Uri,
    unversioned::{
        resolver::{ResolvedSocketAddrs, Resolver},
        transport::{DefaultConnector, NextTimeout},
    },
};
use url::Url;

const CONNECT: Duration = Duration::from_secs(10);
const IDLE: Duration = Duration::from_secs(60);
const HUB: &str = DownloadHost::Hub.domain();

pub fn approved(host: &str) -> Option<DownloadHost> {
    [DownloadHost::Hub, DownloadHost::Delivery]
        .into_iter()
        .find(|server| host == server.domain())
}

pub fn origin(pin: &storage::Artifact) -> Result<Url, ()> {
    Url::parse(&format!(
        "https://{HUB}/{}/resolve/{}/{}",
        pin.repository, pin.revision, pin.filename
    ))
    .map_err(|_| ())
}

pub fn redirect(raw: &str) -> Result<Url, ()> {
    let url = Url::parse(raw).map_err(|_| ())?;
    if url.scheme() != "https"
        || url.domain().and_then(approved).is_none()
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || url.as_str() != raw
    {
        return Err(());
    }
    Ok(url)
}

fn public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => !matches!(
            v4.octets(),
            [0 | 10 | 127 | 224.., ..]
                | [100, 64..=127, ..]
                | [168, 63, 129, 16]
                | [169, 254, ..]
                | [172, 16..=31, ..]
                | [192, 0, 0 | 2, _]
                | [192, 88, 99, _]
                | [192, 168, ..]
                | [198, 18 | 19, ..]
                | [198, 51, 100, _]
                | [203, 0, 113, _]
        ),
        // Only global unicast. Exclude special assignments, documentation,
        // 6to4, and all non-native addresses (including IPv4-mapped IPv6).
        IpAddr::V6(v6) => {
            let [first, second, ..] = v6.segments();
            (0x2000..=0x3fff).contains(&first)
                && !matches!(
                    (first, second),
                    (0x2001, 0..=0x1ff | 0xdb8) | (0x2002, _) | (0x3fff, 0..=0xfff)
                )
        }
    }
}

#[derive(Debug)]
pub struct BlockedAddress;

impl std::fmt::Display for BlockedAddress {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("blocked DNS answer")
    }
}

impl std::error::Error for BlockedAddress {}

#[derive(Debug)]
struct CheckedDns(Option<Url>);

impl CheckedDns {
    fn validate(
        &self,
        addresses: impl Iterator<Item = SocketAddr>,
    ) -> Result<ResolvedSocketAddrs, Error> {
        let mut approved = self.empty();
        for addr in addresses {
            // Validate the entire answer even after ureq's fixed array fills.
            // A late private address must still reject the whole lookup.
            if addr.port() != 443 || !public(addr.ip()) {
                return Err(Error::Other(Box::new(BlockedAddress)));
            }
            if approved.contains(&addr) {
                continue;
            }
            // Keep the resolver's order and a route for each address family.
            if approved.try_push(addr).is_err()
                && approved.iter().all(|a| a.is_ipv4() != addr.is_ipv4())
                && let Some(last) = approved.last_mut()
            {
                *last = addr;
            }
        }
        if approved.is_empty() {
            return Err(Error::HostNotFound);
        }
        Ok(approved)
    }
}

impl Resolver for CheckedDns {
    fn resolve(&self, uri: &Uri, _: &Config, _: NextTimeout) -> Result<ResolvedSocketAddrs, Error> {
        let host = uri.host().ok_or(Error::HostNotFound)?;
        let timeout = if let Some(target) = &self.0 {
            if uri != target.as_str() {
                return Err(Error::HostNotFound);
            }
            if target.as_str() == local_llm_core::search::LOCAL {
                let mut local = self.empty();
                local.push(SocketAddr::from(([127, 0, 0, 1], 8888)));
                return Ok(local);
            }
            SEARCH_CONNECT
        } else if approved(host).is_some() {
            CONNECT
        } else {
            return Err(Error::HostNotFound);
        };
        if uri.scheme_str() != Some("https") || uri.port().is_some() {
            return Err(Error::HostNotFound);
        }
        let (tx, rx) = sync_channel(1);
        let host = host.to_owned();
        std::thread::Builder::new().spawn(move || {
            let _ = tx.send((host.as_str(), 443).to_socket_addrs());
        })?;
        let answers = rx
            .recv_timeout(timeout)
            .map_err(|reason| match reason {
                RecvTimeoutError::Timeout => Error::Timeout(ureq::Timeout::Resolve),
                RecvTimeoutError::Disconnected => Error::HostNotFound,
            })?
            .map_err(|_| Error::HostNotFound)?;
        self.validate(answers)
    }
}

const SEARCH_CONNECT: Duration = Duration::from_secs(5);

pub fn search_agent(target: Url) -> Agent {
    let config = Agent::config_builder()
        .proxy(None)
        .https_only(target.as_str() != local_llm_core::search::LOCAL)
        .http_status_as_error(false)
        .max_redirects(0)
        .max_idle_connections(0)
        .max_response_header_size(32 * 1024)
        .timeout_connect(Some(SEARCH_CONNECT))
        .timeout_global(Some(local_llm_core::search::TIMEOUT))
        .build();
    Agent::with_parts(
        config,
        DefaultConnector::default(),
        CheckedDns(Some(target)),
    )
}

pub fn agent() -> Agent {
    let config = Agent::config_builder()
        .proxy(None)
        .https_only(true)
        .max_redirects(0)
        .max_idle_connections(0)
        .max_response_header_size(32 * 1024)
        .timeout_connect(Some(CONNECT))
        .timeout_per_read(Some(IDLE))
        .timeout_per_write(Some(CONNECT))
        .timeout_recv_response(Some(IDLE))
        .timeout_global(Some(Duration::from_secs(7200)))
        .build();
    Agent::with_parts(config, DefaultConnector::default(), CheckedDns(None))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_dns_answers_are_bounded_but_checked_to_the_end() {
        let dns = CheckedDns(None);
        let first = SocketAddr::from(([1, 1, 1, 1], 443));
        let v6 = "[2606:4700:4700::1111]:443".parse().unwrap();
        let answers = std::iter::repeat_n(first, 20)
            .chain((2..=20).map(|n| SocketAddr::from(([1, 1, 1, n], 443))))
            .chain([v6]);
        let selected = dns.validate(answers.clone()).unwrap();
        assert_eq!(selected.len(), 16);
        assert_eq!(selected[0], first);
        assert_eq!(selected[1], SocketAddr::from(([1, 1, 1, 2], 443)));
        assert!(selected.contains(&v6));
        assert!(matches!(
            dns.validate(answers.chain([SocketAddr::from(([127, 0, 0, 1], 443))])),
            Err(Error::Other(e)) if e.is::<BlockedAddress>()
        ));
    }

    #[test]
    fn no_ambient_proxy_redirect_or_mixed_answer() {
        let config = agent();
        assert!(config.config().proxy().is_none());
        assert_eq!(config.config().max_redirects(), 0);
        for raw in [
            "http://huggingface.co/path",
            "https://huggingface.co.example/path",
            "https://user@huggingface.co/path",
            "https://huggingface.co:8443/path",
            "https://huggingface.co/path#fragment",
            "https://127.0.0.1/",
        ] {
            assert!(redirect(raw).is_err());
        }
        let valid = "1.1.1.1:443".parse().unwrap();
        assert!(CheckedDns(None).validate([valid].into_iter()).is_ok());
        for bad in [
            "127.0.0.1:443",
            "169.254.169.254:443",
            "10.0.0.1:443",
            "[::ffff:1.1.1.1]:443",
            "[::1]:443",
            "[fe80::1]:443",
            "[2001:db8::1]:443",
            "[fc00::1]:443",
        ] {
            assert!(
                CheckedDns(None)
                    .validate([valid, bad.parse().unwrap()].into_iter())
                    .is_err()
            );
        }
    }
}
