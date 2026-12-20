//! A resumable prefix is never an installed model. Only the supervisor can
//! publish, after confirming both a clean helper exit and a still-live job.
use super::{Models, Pin, Stamp};
use crate::{ModelId, artifact, index};
use local_llm_core::downloads::Headers;
use sha2::{Digest, Sha256};
use std::{
    fs::Permissions,
    io::{self, ErrorKind, Read, Write},
    os::unix::fs::PermissionsExt,
};

pub struct Staged {
    model: ModelId,
    stamp: Stamp,
}

fn names(id: ModelId) -> (String, String) {
    let file = artifact(id).filename;
    (format!("{file}.part"), format!("{file}.validator"))
}

fn interrupted(cancelled: &impl Fn() -> bool) -> io::Result<()> {
    if cancelled() {
        return Err(ErrorKind::Interrupted.into());
    }
    Ok(())
}

impl Models {
    // Store only the catalog digest and a fingerprint of the strong ETag.
    fn validator(&self, name: &str, pin: Pin) -> io::Result<Option<[u8; 32]>> {
        if !self.dir.exists(name)? {
            return Ok(None);
        }
        let mut input = self.dir.read(name)?;
        if input.metadata()?.len() != 64 {
            return Ok(None);
        }
        let mut digest = [0; 32];
        input.read_exact(&mut digest)?;
        if digest != pin.sha256 {
            return Ok(None);
        }
        input.read_exact(&mut digest)?;
        Ok(Some(digest))
    }

    pub fn resumable(&self, id: ModelId) -> io::Result<Option<u64>> {
        let (part, tag) = names(id);
        let pin = Pin::from(id);
        if !self.dir.exists(&part)? || self.validator(&tag, pin)?.is_none() {
            return Ok(None);
        }
        let n = self.dir.pin(&part)?.metadata()?.len();
        Ok((0 < n && n < pin.bytes).then_some(n))
    }

    pub fn discard_partial(&self, id: ModelId) -> io::Result<()> {
        let (part, tag) = names(id);
        for name in [part, tag] {
            if self.dir.exists(&name)? {
                self.dir.delete(&name)?;
            }
        }
        Ok(())
    }

    /// Call connect only after checking free space and rehashing the prefix.
    /// Hold a single storage writer throughout. No external path is accepted.
    pub fn stage<R: Read>(
        &self,
        id: ModelId,
        offset: u64,
        connect: impl FnOnce() -> io::Result<(Headers, R)>,
        cancelled: impl Fn() -> bool,
        progress: impl FnMut(u64),
    ) -> io::Result<Staged> {
        self.stage_pin(id, id.into(), offset, connect, cancelled, progress)
    }

    fn stage_pin<R: Read>(
        &self,
        id: ModelId,
        pin: Pin,
        offset: u64,
        connect: impl FnOnce() -> io::Result<(Headers, R)>,
        cancelled: impl Fn() -> bool,
        mut progress: impl FnMut(u64),
    ) -> io::Result<Staged> {
        let left = pin
            .bytes
            .checked_sub(offset)
            .filter(|n| *n != 0)
            .ok_or(ErrorKind::InvalidData)?;
        self.dir.space(left)?;
        let (part, tag) = names(id);
        let mut hash = Sha256::new();
        let mut buffer = [0; 64 * 1024];
        let existing = if offset == 0 {
            None
        } else {
            let expected = self.validator(&tag, pin)?.ok_or(ErrorKind::InvalidData)?;
            let mut file = self.dir.append(&part)?;
            if file.metadata()?.len() != offset {
                return Err(ErrorKind::InvalidData.into());
            }
            let mut prefix = (&mut file).take(offset);
            while prefix.limit() > 0 {
                interrupted(&cancelled)?;
                let count = prefix.read(&mut buffer)?;
                if count == 0 {
                    return Err(ErrorKind::InvalidData.into());
                }
                hash.update(&buffer[..count]);
            }
            Some((file, expected))
        };
        interrupted(&cancelled)?;
        let (headers, mut source) = connect()?;
        interrupted(&cancelled)?;
        let validator = headers
            .etag
            .map(|v| <[u8; 32]>::from(Sha256::digest(v.as_bytes())));
        let mut file = match existing {
            Some((file, expected)) => {
                if Some(expected) != validator || file.metadata()?.len() != offset {
                    return Err(ErrorKind::InvalidData.into());
                }
                file
            }
            None => {
                self.discard_partial(id)?;
                self.dir.replace(&part, |_| Ok(()))?;
                if let Some(digest) = validator {
                    self.dir.replace(&tag, |out| {
                        out.write_all(&pin.sha256)?;
                        out.write_all(&digest)
                    })?;
                }
                self.dir.append(&part)?
            }
        };
        let mut received = offset;
        loop {
            interrupted(&cancelled)?;
            let n = source.read(&mut buffer)?;
            interrupted(&cancelled)?;
            if n == 0 {
                break;
            }
            received = received
                .checked_add(n as u64)
                .ok_or(ErrorKind::InvalidData)?;
            if received > pin.bytes {
                self.discard_partial(id)?;
                return Err(ErrorKind::InvalidData.into());
            }
            file.write_all(&buffer[..n])?;
            hash.update(&buffer[..n]);
            progress(received);
        }
        if received < pin.bytes {
            return Err(ErrorKind::UnexpectedEof.into());
        }
        if hash.finalize()[..] != pin.sha256 {
            self.discard_partial(id)?;
            return Err(ErrorKind::InvalidData.into());
        }
        interrupted(&cancelled)?;
        file.set_permissions(Permissions::from_mode(0o400))?;
        file.sync_all()?;
        let stamp = Stamp::read(&file, pin)?;
        Ok(Staged { model: id, stamp })
    }

    pub fn commit(&mut self, staged: Staged) -> io::Result<()> {
        let id = staged.model;
        let (part, tag) = names(id);
        if self.dir.exists(&tag)? {
            self.dir.delete(&tag)?;
        }
        staged.stamp.matches(&self.dir.pin(&part)?)?;
        self.verified[index(id)] = None;
        self.dir.rename(&part, artifact(id).filename)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, fs::File};

    #[test]
    fn resume_is_bound_to_pin_and_validator_and_preserves_prior_install() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let mut models = Models::open(&File::open(root.path())?)?;
        let id = ModelId::Fast;
        let pin = Pin {
            bytes: 6,
            sha256: Sha256::digest(b"abcdef").into(),
        };
        let feed = |etag: &str, data: &'static [u8]| {
            Ok((
                Headers {
                    etag: Some(etag.into()),
                },
                data,
            ))
        };
        models.publish(id, pin, &b"abcdef"[..])?;
        let stopped = Cell::new(false);
        assert!(
            models
                .stage_pin(
                    id,
                    pin,
                    0,
                    || feed("a", b"abc"),
                    || stopped.get(),
                    |_| stopped.set(true)
                )
                .is_err()
        );
        assert!(
            models
                .stage_pin(id, pin, 3, || feed("b", b"def"), || false, |_| {})
                .is_err()
        );
        let done = models.stage_pin(id, pin, 3, || feed("a", b"def"), || false, |_| {})?;
        models.commit(done)?;
        for data in [&b"abcdef!"[..], b"abcdef"[..5].as_ref(), b"abcdeg"] {
            assert!(
                models
                    .stage_pin(id, pin, 0, || feed("a", data), || false, |_| {})
                    .is_err()
            );
            models.verify_pin(id, pin, || false)?;
        }
        assert!(!models.dir.exists(&names(id).0)?);
        Ok(())
    }
}
