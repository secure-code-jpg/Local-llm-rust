//! The URL passed to TLS keeps the reviewed hostname. Only the connector gets
//! the validated addresses. Never hand it an unvalidated fallback resolver.
use std::{
    net::{IpAddr, SocketAddr, ToSocketAddrs},
    sync::mpsc::sync_channel,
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
const HUB: &str = "huggingface.co";

fn approved(host: &str) -> bool {
    matches!(host, HUB | "us.aws.cdn.hf.co")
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
        || !url.domain().is_some_and(approved)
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
struct CheckedDns;

impl CheckedDns {
    fn validate(
        &self,
        addresses: impl Iterator<Item = SocketAddr>,
    ) -> Result<ResolvedSocketAddrs, Error> {
        let mut approved = self.empty();
        for addr in addresses {
            if addr.port() != 443 || !public(addr.ip()) || approved.len() >= 16 {
                return Err(Error::HostNotFound);
            }
            approved.push(addr);
        }
        if approved.is_empty() {
            return Err(Error::HostNotFound);
        }
        Ok(approved)
    }
}

impl Resolver for CheckedDns {
    fn resolve(&self, uri: &Uri, _: &Config, _: NextTimeout) -> Result<ResolvedSocketAddrs, Error> {
        let host = uri
            .host()
            .filter(|h| approved(h))
            .ok_or(Error::HostNotFound)?;
        if uri.scheme_str() != Some("https") || uri.port().is_some() {
            return Err(Error::HostNotFound);
        }
        let (tx, rx) = sync_channel(1);
        let host = host.to_owned();
        std::thread::Builder::new().spawn(move || {
            let _ = tx.send((host.as_str(), 443).to_socket_addrs());
        })?;
        let answers = rx
            .recv_timeout(CONNECT)
            .map_err(|_| Error::HostNotFound)??;
        self.validate(answers)
    }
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
    Agent::with_parts(config, DefaultConnector::default(), CheckedDns)
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(CheckedDns.validate([valid].into_iter()).is_ok());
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
                CheckedDns
                    .validate([valid, bad.parse().unwrap()].into_iter())
                    .is_err()
            );
        }
    }
}
