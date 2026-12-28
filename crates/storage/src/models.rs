mod download;
use crate::{
    ModelId, artifact,
    files::{self, Dir},
    index,
};
pub use download::Staged;
use local_llm_core::{
    Id,
    wire::{Direction, Message},
};
use rustix::fs::{self, OFlags, StatVfsMountFlags};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{File, Permissions},
    io::{self, ErrorKind, Read, Write},
    os::{
        fd::{AsFd, BorrowedFd},
        unix::fs::{MetadataExt, PermissionsExt},
    },
};

#[derive(Clone, Copy, Eq, PartialEq)]
struct Pin {
    bytes: u64,
    sha256: [u8; 32],
}

impl From<ModelId> for Pin {
    fn from(id: ModelId) -> Self {
        let model = artifact(id);
        Self {
            bytes: model.bytes,
            sha256: model.sha256,
        }
    }
}

impl Pin {
    fn check(
        self,
        source: impl Read,
        mut output: impl Write,
        mut cancelled: impl FnMut() -> bool,
    ) -> io::Result<()> {
        let mut input = source.take(self.bytes.checked_add(1).ok_or(ErrorKind::InvalidData)?);
        let mut hash = Sha256::new();
        let mut buffer = [0; 64 * 1024];
        loop {
            if cancelled() {
                return Err(ErrorKind::Interrupted.into());
            }
            let n = input.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            if input.limit() == 0 {
                return Err(ErrorKind::InvalidData.into());
            }
            hash.update(&buffer[..n]);
            output.write_all(&buffer[..n])?;
        }
        if input.limit() != 1 || hash.finalize()[..] != self.sha256 {
            return Err(ErrorKind::InvalidData.into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
struct Stamp {
    device: u64,
    inode: u64,
    changed: (i64, i64),
    modified: (i64, i64),
    pin: Pin,
}

impl Stamp {
    fn check_bound(self, file: &File) -> io::Result<()> {
        if fs::fcntl_getfl(file)?.intersects(OFlags::WRONLY | OFlags::RDWR | OFlags::PATH)
            || !fs::fstatvfs(file)?
                .f_flag
                .contains(StatVfsMountFlags::RDONLY)
        {
            return Err(ErrorKind::PermissionDenied.into());
        }
        self.matches(file)
    }

    fn read(file: &File, pin: Pin) -> io::Result<Self> {
        let meta = file.metadata()?;
        if !meta.is_file()
            || meta.nlink() != 1
            || meta.mode() & 0o7777 != 0o400
            || meta.len() != pin.bytes
        {
            return Err(ErrorKind::InvalidData.into());
        }
        Ok(Self {
            device: meta.dev(),
            inode: meta.ino(),
            changed: (meta.ctime(), meta.ctime_nsec()),
            modified: (meta.mtime(), meta.mtime_nsec()),
            pin,
        })
    }

    fn matches(self, file: &File) -> io::Result<()> {
        if Self::read(file, self.pin)? != self {
            return Err(ErrorKind::InvalidData.into());
        }
        Ok(())
    }
}

/// The optional NPU sandbox receives one fixed read-only bind. Verify
/// its identity before exposing the descriptor to native model parsers.
pub fn verified_npu_model(id: ModelId, cancelled: impl FnMut() -> bool) -> io::Result<File> {
    let file = files::open_storage(
        std::path::Path::new("/weights.gguf"),
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK,
    )?;
    let pin = Pin::from(id);
    let stamp = Stamp::read(&file, pin)?;
    stamp.check_bound(&file)?;
    pin.check(&file, io::sink(), cancelled)?;
    stamp.check_bound(&file)?;
    Ok(file)
}

pub struct Models {
    dir: Dir,
    verified: [Option<Stamp>; 4],
}

impl Models {
    pub(super) fn open(data: &File) -> io::Result<Self> {
        Ok(Self {
            dir: Dir::private(data, "models")?,
            verified: [None; 4],
        })
    }

    /// Presence alone never authorizes loading.
    pub fn present(&self, id: ModelId) -> io::Result<bool> {
        self.dir.exists(artifact(id).filename)
    }

    /// Consume exactly one approved stream. The supervisor owns cancellation and EOF.
    pub fn install(&mut self, id: ModelId, source: impl Read) -> io::Result<()> {
        self.publish(id, id.into(), source)
    }

    fn publish(&mut self, id: ModelId, pin: Pin, source: impl Read) -> io::Result<()> {
        self.verified[index(id)] = None;
        self.dir.replace(artifact(id).filename, |file| {
            // Only the original, exclusive descriptor can write the staged object.
            file.set_permissions(Permissions::from_mode(0o400))?;
            pin.check(source, &mut *file, || false)?;
            Stamp::read(file, pin)?;
            Ok(())
        })
    }

    pub fn delete(&mut self, id: ModelId) -> io::Result<()> {
        self.verified[index(id)] = None;
        self.dir.delete(artifact(id).filename)
    }

    /// Keep the returned lease until the supervisor confirms worker exit.
    pub fn verify(
        &mut self,
        id: ModelId,
        cancelled: impl FnMut() -> bool,
    ) -> io::Result<Handoff<'_>> {
        self.verify_pin(id, id.into(), cancelled)
    }

    fn verify_pin(
        &mut self,
        id: ModelId,
        pin: Pin,
        mut cancelled: impl FnMut() -> bool,
    ) -> io::Result<Handoff<'_>> {
        let cached = &mut self.verified[index(id)];
        let previous = cached.take();
        let name = artifact(id).filename;
        let path = self.dir.pin(name)?;
        let stamp = Stamp::read(&path, pin)?;
        if previous != Some(stamp) {
            let file = self.dir.read(name)?;
            stamp.matches(&file)?;
            pin.check(&file, io::sink(), &mut cancelled)?;
            stamp.matches(&file)?;
        }
        if cancelled() {
            return Err(ErrorKind::Interrupted.into());
        }
        stamp.matches(&self.dir.pin(name)?)?;
        *cached = Some(stamp);
        Ok(Handoff {
            dir: &self.dir,
            id,
            path,
            cached,
        })
    }
}

/// Pins one verified inode without retaining a readable mapping or a writable handle.
pub struct Handoff<'a> {
    dir: &'a Dir,
    id: ModelId,
    path: File,
    cached: &'a mut Option<Stamp>,
}

/// Sent only on a fresh worker's private pipe. Never accept paths from IPC.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub generation: Id,
    pub model: ModelId,
    device: u64,
    inode: u64,
    changed: (i64, i64),
    modified: (i64, i64),
}

impl Message for Binding {
    const DIRECTION: Direction = Direction::Binding;
}

impl Binding {
    /// Called only after the inference sandbox checks. Match the supervisor's
    /// verified inode, including times, on a read-only bind before native code.
    pub fn open(&self) -> io::Result<File> {
        let path = std::env::home_dir()
            .ok_or(ErrorKind::NotFound)?
            .join(".var/app/io.github.secure_code_jpg.LocalLlm/data/models")
            .join(artifact(self.model).filename);
        let file = files::open_storage(
            &path,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK,
        )?;
        let stamp = Stamp {
            device: self.device,
            inode: self.inode,
            changed: self.changed,
            modified: self.modified,
            pin: self.model.into(),
        };
        stamp.check_bound(&file)?;
        Ok(file)
    }
}

impl Handoff<'_> {
    pub fn binding(&mut self, generation: Id) -> io::Result<Binding> {
        self.recheck(None)?;
        let stamp = self.cached.ok_or(ErrorKind::InvalidData)?;
        Ok(Binding {
            generation,
            model: self.id,
            device: stamp.device,
            inode: stamp.inode,
            changed: stamp.changed,
            modified: stamp.modified,
        })
    }

    /// For the portal's sandbox-expose-fd-ro option only.
    pub fn exposure(&mut self) -> io::Result<BorrowedFd<'_>> {
        self.recheck(None)?;
        Ok(self.path.as_fd())
    }

    /// Require the opened worker file to be the same object on a read-only mount.
    pub fn check_bound(&mut self, file: &File) -> io::Result<()> {
        self.recheck(Some(file))
    }

    fn recheck(&mut self, bound: Option<&File>) -> io::Result<()> {
        // Any uncertainty invalidates the handoff and the session cache together.
        let stamp = self.cached.take().ok_or(ErrorKind::InvalidData)?;
        if let Some(file) = bound {
            stamp.check_bound(file)?;
        }
        stamp.matches(&self.dir.pin(artifact(self.id).filename)?)?;
        stamp.matches(&self.path)?;
        *self.cached = Some(stamp);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    const ID: ModelId = ModelId::Fast;
    const GOOD: &[u8] = b"tiny fixture";

    fn fixture() -> Pin {
        Pin {
            bytes: GOOD.len() as u64,
            sha256: Sha256::digest(GOOD).into(),
        }
    }

    #[test]
    fn failed_writes_and_restarts_preserve_the_last_commit() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let data = File::open(root.path())?;
        let dir = root.path().join("models");
        let path = dir.join(artifact(ID).filename);
        let pending = dir.join(".pending-v1");
        let mut models = Models::open(&data)?;
        models.publish(ID, fixture(), GOOD)?;
        let inode = path.metadata()?.ino();
        for bad in [&b"tiny fixtur"[..], b"tiny fixture!", b"tiny fixturE"] {
            assert!(models.publish(ID, fixture(), bad).is_err());
            assert!(!pending.exists());
            assert_eq!(path.metadata()?.ino(), inode);
        }
        let failed = models.dir.replace(artifact(ID).filename, |out| {
            out.write_all(b"partial")?;
            Err(ErrorKind::StorageFull.into())
        });
        assert!(matches!(failed, Err(e) if e.kind() == ErrorKind::StorageFull));
        // Simulate a crash after staging, before rename.
        models
            .dir
            .replace(".pending-v1-snapshot", |out| out.write_all(b"partial"))?;
        fs::rename(dir.join(".pending-v1-snapshot"), &pending)?;
        drop(models);
        let mut models = Models::open(&data)?;
        assert!(!pending.exists());
        assert_eq!(path.metadata()?.ino(), inode);
        models.verify_pin(ID, fixture(), || false)?;
        models.publish(ID, fixture(), GOOD)?;
        drop(models);
        let mut models = Models::open(&data)?;
        assert_ne!(path.metadata()?.ino(), inode);
        assert_eq!(path.metadata()?.mode() & 0o777, 0o400);
        models.verify_pin(ID, fixture(), || false)?;
        models.delete(ID)?;
        assert!(!models.present(ID)?);
        Ok(())
    }

    #[test]
    fn recheck_the_inode_during_hashing_and_at_handoff() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let mut models = Models::open(&File::open(root.path())?)?;
        let path = root.path().join("models").join(artifact(ID).filename);
        let other = root.path().join("replacement");
        models.publish(ID, fixture(), GOOD)?;
        assert!(models.verify_pin(ID, fixture(), || true).is_err());
        fs::copy(&path, &other)?;
        let mut calls = 0;
        let changed = models.verify_pin(ID, fixture(), || {
            calls += 1;
            if calls == 2 {
                assert!(fs::rename(&other, &path).is_ok());
            }
            false
        });
        assert!(changed.is_err());
        let mut lease = models.verify_pin(ID, fixture(), || false)?;
        assert!(rustix::fs::fcntl_getfl(lease.exposure()?)?.contains(OFlags::PATH));
        assert!(lease.check_bound(&File::open(&path)?).is_err());
        assert!(lease.exposure().is_err());
        models.verify_pin(ID, fixture(), || false)?;
        let mut checks = 0;
        let mut warm = models.verify_pin(ID, fixture(), || {
            checks += 1;
            false
        })?;
        assert_eq!(checks, 1, "unchanged object should skip hashing");
        fs::write(&other, b"tiny fixturE")?;
        fs::set_permissions(&other, Permissions::from_mode(0o400))?;
        fs::rename(&other, &path)?;
        assert!(warm.exposure().is_err());
        assert!(models.verify_pin(ID, fixture(), || false).is_err());
        fs::remove_file(&path)?;
        symlink(&other, &path)?;
        assert!(models.publish(ID, fixture(), GOOD).is_err());
        assert!(models.verify_pin(ID, fixture(), || false).is_err());
        assert!(!other.exists());
        Ok(())
    }
}
