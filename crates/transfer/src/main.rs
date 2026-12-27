#![forbid(unsafe_code)]
//! Exactly one transfer per process. The parent owns all files and hashing.
//! stdin = one authorization, stdout = one reply followed by raw model bytes.
mod destination;
mod search;

use local_llm_core::{
    downloads::{self, Download, DownloadReply, Failure, Headers, JOB_FRAME, Operation},
    wire::{self, Message},
};
use sandbox::Role;
use std::{
    io::{self, Read, Write},
    process::ExitCode,
};
use ureq::{
    Body,
    http::{HeaderMap, Response},
};

fn one<'a>(headers: &'a HeaderMap, key: &str) -> Result<Option<&'a str>, ()> {
    let mut values = headers.get_all(key).iter();
    let first = values.next();
    if values.next().is_some() {
        return Err(());
    }
    first.map(|h| h.to_str().map_err(|_| ())).transpose()
}

fn validate(response: &Response<Body>, offset: u64, size: u64) -> Result<Headers, ()> {
    let headers = response.headers();
    let remaining = size.checked_sub(offset).filter(|n| *n > 0).ok_or(())?;
    let status = response.status().as_u16();
    let range = one(headers, "content-range")?;
    if offset == 0 {
        if status != 200 || range.is_some() {
            return Err(());
        }
    } else if status != 206 || range != Some(format!("bytes {offset}-{}/{size}", size - 1).as_str())
    {
        return Err(());
    }
    if one(headers, "content-length")? != Some(remaining.to_string().as_str())
        || headers.contains_key("transfer-encoding")
        || one(headers, "content-encoding")?.is_some_and(|v| !v.eq_ignore_ascii_case("identity"))
    {
        return Err(());
    }
    let etag = one(headers, "etag")?.filter(|s| {
        (3..=130).contains(&s.len())
            && s.starts_with('"')
            && s.ends_with('"')
            && s.as_bytes()[1..s.len() - 1]
                .iter()
                .all(|c| c.is_ascii_graphic() && *c != b'"')
    });
    if offset != 0 && etag.is_none() {
        return Err(());
    }
    Ok(Headers {
        etag: etag.map(str::to_owned),
    })
}

fn transport(url: &url::Url, error: ureq::Error) -> Failure {
    let Some(host) = url.domain().and_then(destination::approved) else {
        return Failure::Redirect;
    };
    match error {
        ureq::Error::HostNotFound | ureq::Error::Timeout(ureq::Timeout::Resolve) => {
            Failure::Dns(host)
        }
        ureq::Error::Other(e) if e.is::<destination::BlockedAddress>() => Failure::Blocked(host),
        ureq::Error::Timeout(_) => Failure::Timeout,
        ureq::Error::Io(e) if e.kind() == io::ErrorKind::TimedOut => Failure::Timeout,
        ureq::Error::Tls(_) | ureq::Error::Rustls(_) => Failure::Tls,
        ureq::Error::StatusCode(code) => Failure::Http(code),
        ureq::Error::Protocol(_) | ureq::Error::LargeResponseHeader(..) => Failure::Response,
        _ => Failure::Connect,
    }
}

fn open(
    job: &Download,
    mut get: impl FnMut(&url::Url, u64) -> Result<Response<Body>, ureq::Error>,
) -> Result<(Headers, Body), Failure> {
    let pin = storage::artifact(job.model);
    if job.offset >= pin.bytes {
        return Err(Failure::Response);
    }
    let mut url = destination::origin(pin).map_err(|_| Failure::Redirect)?;
    for hop in 0..=4 {
        let response = get(&url, job.offset).map_err(|err| transport(&url, err))?;
        if matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
            if hop == 4 {
                break;
            }
            url = one(response.headers(), "location")
                .and_then(|value| destination::redirect(value.ok_or(())?))
                .map_err(|_| Failure::Redirect)?;
            continue;
        }
        let headers = validate(&response, job.offset, pin.bytes).map_err(|_| Failure::Response)?;
        return Ok((headers, response.into_body()));
    }
    Err(Failure::Redirect)
}

fn fetch(
    job: Download,
    get: impl FnMut(&url::Url, u64) -> Result<Response<Body>, ureq::Error>,
    mut output: impl Write,
) -> Result<(), ()> {
    let (headers, mut body) = match open(&job, get) {
        Ok(response) => response,
        Err(error) => {
            downloads::send(output, &DownloadReply(Err(error))).map_err(|_| ())?;
            return Err(());
        }
    };
    downloads::send(&mut output, &DownloadReply(Ok(headers))).map_err(|_| ())?;
    let mut input = body.as_reader();
    let mut buffer = [0; 64 * 1024];
    let mut left = storage::artifact(job.model).bytes - job.offset;
    while left != 0 {
        let limit = left.min(buffer.len() as u64) as usize;
        let n = input.read(&mut buffer[..limit]).map_err(|_| ())?;
        if n == 0 {
            return Err(());
        }
        output.write_all(&buffer[..n]).map_err(|_| ())?;
        left -= n as u64;
    }
    if input.read(&mut buffer[..1]).map_err(|_| ())? != 0 {
        return Err(());
    }
    output.flush().map_err(|_| ())
}

fn report(id: local_llm_core::Id, result: local_llm_core::search::Outcome) -> Result<(), ()> {
    use local_llm_core::search::Report;
    local_llm_core::cpu::send(
        &mut io::stdout().lock(),
        &Report(id, result),
        &mut [0; Report::MAX + 4],
    )
    .map_err(|_| ())
}

fn run() -> Result<(), ()> {
    sandbox::enter(Role::Transfer)
        .and_then(|()| sandbox::context(Role::Transfer))
        .map_err(|_| ())?;
    let job =
        match wire::read::<Operation>(io::stdin().lock(), &mut [0; JOB_FRAME]).map_err(|_| ())? {
            Operation::Download(job) => job,
            Operation::Search(id, spec) => return report(id, search::run(spec)),
            Operation::Read(id, targets) => return report(id, search::read(targets)),
        };
    let agent = destination::agent();
    fetch(
        job,
        |url, offset| {
            let mut req = agent
                .get(url.as_str())
                .header("accept-encoding", "identity");
            if offset != 0 {
                req = req.header("range", format!("bytes={offset}-"));
            }
            req.call()
        },
        io::stdout().lock(),
    )
}

fn main() -> ExitCode {
    if run().is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use local_llm_core::{Model, downloads::DownloadHost};

    #[test]
    fn dns_errors_identify_the_failed_hop_without_returning_the_url() {
        let job = Download {
            model: Model::Fast,
            offset: 0,
        };
        assert!(matches!(
            open(&job, |_, _| Err(ureq::Error::HostNotFound)),
            Err(Failure::Dns(DownloadHost::Hub))
        ));
        let result = open(&job, |url, _| {
            if url.domain() == Some(DownloadHost::Hub.domain()) {
                Ok(Response::builder()
                    .status(302)
                    .header("location", "https://us.aws.cdn.hf.co/test?dummy=1")
                    .body(Body::builder().data(b""))
                    .unwrap())
            } else {
                Err(ureq::Error::Other(Box::new(destination::BlockedAddress)))
            }
        });
        assert!(matches!(
            result,
            Err(Failure::Blocked(DownloadHost::Delivery))
        ));
    }

    #[test]
    fn resume_requires_exact_range_and_length_before_sending_any_bytes() {
        let size = storage::artifact(Model::Fast).bytes;
        let offset = size - 3;
        let range = format!("bytes {offset}-{}/{size}", size - 1);
        for (status, start, length, valid) in [
            (200, range.as_str(), "3", false),
            (416, range.as_str(), "3", false),
            (206, "bytes 0-2/3", "3", false),
            (206, range.as_str(), "4", false),
            (206, range.as_str(), "3", true),
        ] {
            let mut data = Vec::new();
            let result = fetch(
                Download {
                    model: Model::Fast,
                    offset,
                },
                |url, from| {
                    assert_eq!(from, offset);
                    assert_eq!(url.domain(), Some("huggingface.co"));
                    Ok(Response::builder()
                        .status(status)
                        .header("etag", "\"abc\"")
                        .header("content-range", start)
                        .header("content-length", length)
                        .body(Body::builder().data(b"end"))
                        .unwrap())
                },
                &mut data,
            );
            assert_eq!(result.is_ok(), valid);
            let mut payload = data.as_slice();
            let DownloadReply(reply) =
                wire::read(&mut payload, &mut [0; downloads::FRAME]).unwrap();
            assert_eq!(reply.is_ok(), valid);
            assert_eq!(payload, if valid { &b"end"[..] } else { b"" });
        }
    }

    #[test]
    fn fresh_transfer_rejects_partial_or_ambiguous_framing() {
        let mut response = Response::builder()
            .status(200)
            .header("content-length", "3")
            .body(Body::builder().data(b"abc"))
            .unwrap();
        assert!(validate(&response, 0, 3).is_ok());
        assert!(validate(&response, 0, 4).is_err());
        for (key, value) in [
            ("content-range", "bytes 0-2/3"),
            ("content-encoding", "gzip"),
            ("transfer-encoding", "chunked"),
            ("content-length", "4"),
        ] {
            response.headers_mut().append(key, value.parse().unwrap());
            assert!(validate(&response, 0, 3).is_err());
            response.headers_mut().remove(key);
        }
    }

    #[test]
    fn redirect_limit_has_no_retry_or_payload() {
        let mut requests = 0;
        let result = fetch(
            Download {
                model: Model::Fast,
                offset: 0,
            },
            |_, _| {
                requests += 1;
                Ok(Response::builder()
                    .status(302)
                    .header("location", "https://huggingface.co/path")
                    .body(Body::builder().data(b""))
                    .unwrap())
            },
            io::sink(),
        );
        assert!(result.is_err());
        assert_eq!(requests, 5);
    }
}
