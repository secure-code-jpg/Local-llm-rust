#![forbid(unsafe_code)]
//! Exactly one transfer per process. The parent owns all files and hashing.
//! stdin = one authorization, stdout = raw bytes, stderr = typed metadata only.
mod destination;
mod search;

use local_llm_core::{
    downloads::{self, Download, Headers, JOB_FRAME, Operation},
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

fn fetch(
    job: Download,
    mut get: impl FnMut(&url::Url, u64) -> Result<Response<Body>, ()>,
    metadata: impl Write,
    mut output: impl Write,
) -> Result<(), ()> {
    let pin = storage::artifact(job.model);
    if job.offset >= pin.bytes {
        return Err(());
    }
    let mut url = destination::origin(pin)?;
    for hop in 0..=4 {
        let mut response = get(&url, job.offset)?;
        if matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
            if hop == 4 {
                return Err(());
            }
            url = destination::redirect(one(response.headers(), "location")?.ok_or(())?)?;
            continue;
        }
        let headers = validate(&response, job.offset, pin.bytes)?;
        downloads::send(metadata, &headers).map_err(|_| ())?;
        let mut input = response.body_mut().as_reader();
        let mut buffer = [0; 64 * 1024];
        let mut left = pin.bytes - job.offset;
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
        return output.flush().map_err(|_| ());
    }
    Err(())
}

fn run() -> Result<(), ()> {
    sandbox::enter(Role::Transfer)
        .and_then(|()| sandbox::context(Role::Transfer))
        .map_err(|_| ())?;
    let job =
        match wire::read::<Operation>(io::stdin().lock(), &mut [0; JOB_FRAME]).map_err(|_| ())? {
            Operation::Download(job) => job,
            Operation::Search(id, spec) => {
                let report = local_llm_core::search::Report(id, search::run(spec));
                return local_llm_core::cpu::send(
                    &mut io::stdout().lock(),
                    &report,
                    &mut [0; local_llm_core::search::Report::MAX + 4],
                )
                .map_err(|_| ());
            }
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
            req.call().map_err(|_| ())
        },
        io::stderr().lock(),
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
    use local_llm_core::Model;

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
            let mut metadata = Vec::new();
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
                &mut metadata,
                &mut data,
            );
            assert_eq!(result.is_ok(), valid);
            assert_eq!(!metadata.is_empty(), valid);
            assert_eq!(data.as_slice(), if valid { &b"end"[..] } else { b"" });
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
            io::sink(),
        );
        assert!(result.is_err());
        assert_eq!(requests, 5);
    }
}
