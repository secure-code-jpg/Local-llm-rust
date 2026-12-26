//! All paths after opening the XDG roots are single, internally generated names.
//! The supervisor holds the writer lock before cleanup and throughout publication.
use rustix::{
    fs::{self, AtFlags, Mode, OFlags, ResolveFlags},
    io::Errno,
    process::geteuid,
};
use std::{
    fs::File,
    io::{self, ErrorKind},
    os::unix::fs::MetadataExt,
    path::{Component, Path},
};

const TEMP: &str = ".pending-v1";
const DIRECTORY: OFlags = OFlags::DIRECTORY
    .union(OFlags::CLOEXEC)
    .union(OFlags::NOFOLLOW);

// Flatpak can reproduce the host's /home -> var/home link. Inspect only
// this fixed link. One extra byte rules out a truncated, longer target.
fn home_is_var_home() -> bool {
    let mut target = [0; b"/var/home".len() + 1];
    fs::readlinkat_raw(fs::CWD, c"/home", &mut target[..])
        .is_ok_and(|len| matches!(&target[..len], b"var/home" | b"/var/home"))
}

pub(super) fn open_storage(path: &Path, flags: OFlags) -> io::Result<File> {
    if !path.is_absolute() || path.components().any(|c| c == Component::ParentDir) {
        return Err(ErrorKind::InvalidInput.into());
    }
    let open = |path: &Path| {
        fs::openat2(
            fs::CWD,
            path,
            flags,
            Mode::empty(),
            ResolveFlags::NO_SYMLINKS,
        )
    };
    let result = open(path);
    if matches!(result, Err(Errno::LOOP))
        && let Ok(suffix) = path.strip_prefix("/home")
        && home_is_var_home()
    {
        // Retry with a fixed prefix. Neither open follows any symlinks.
        return Ok(open(&Path::new("/var/home").join(suffix))?.into());
    }
    Ok(result?.into())
}

pub(super) fn root(path: &Path) -> io::Result<File> {
    let file = open_storage(path, DIRECTORY)?;
    let meta = file.metadata()?;
    if meta.uid() != geteuid().as_raw() || meta.mode() & 0o022 != 0 {
        return Err(ErrorKind::PermissionDenied.into());
    }
    file.try_lock()?;
    Ok(file)
}

pub(super) struct Dir(File);

impl Dir {
    pub fn private(parent: &File, name: &str) -> io::Result<Self> {
        match fs::mkdirat(parent, name, Mode::RWXU) {
            Ok(()) => parent.sync_all()?,
            Err(Errno::EXIST) => (),
            Err(error) => return Err(error.into()),
        }
        let file = File::from(fs::openat(parent, name, DIRECTORY, Mode::empty())?);
        let meta = file.metadata()?;
        if meta.uid() != geteuid().as_raw() || meta.mode() & 0o7777 != 0o700 {
            return Err(ErrorKind::PermissionDenied.into());
        }
        let dir = Self(file);
        if dir.exists(TEMP)? {
            dir.delete(TEMP)?;
        }
        Ok(dir)
    }

    fn open(&self, name: &str, flags: OFlags) -> io::Result<File> {
        let file = File::from(fs::openat(
            &self.0,
            name,
            flags | OFlags::CLOEXEC | OFlags::NOFOLLOW,
            Mode::empty(),
        )?);
        let meta = file.metadata()?;
        if !meta.is_file()
            || meta.uid() != geteuid().as_raw()
            || meta.nlink() != 1
            || !matches!(meta.mode() & 0o7777, 0o400 | 0o600)
        {
            return Err(ErrorKind::InvalidData.into());
        }
        Ok(file)
    }

    pub fn space(&self, needed: u64) -> io::Result<()> {
        let stat = fs::fstatvfs(&self.0)?;
        let free = stat
            .f_bavail
            .checked_mul(stat.f_frsize)
            .ok_or(ErrorKind::InvalidData)?;
        if free < needed {
            return Err(ErrorKind::StorageFull.into());
        }
        Ok(())
    }

    pub fn append(&self, name: &str) -> io::Result<File> {
        self.open(
            name,
            OFlags::RDWR | OFlags::APPEND | OFlags::NONBLOCK | OFlags::NOCTTY,
        )
    }

    pub fn rename(&self, old: &str, new: &str) -> io::Result<()> {
        self.exists(new)?;
        fs::renameat(&self.0, old, &self.0, new)?;
        self.0.sync_all()
    }

    pub fn entries(&self) -> io::Result<fs::Dir> {
        Ok(fs::Dir::read_from(&self.0)?)
    }

    pub fn pin(&self, name: &str) -> io::Result<File> {
        self.open(name, OFlags::PATH)
    }

    pub fn read(&self, name: &str) -> io::Result<File> {
        self.open(name, OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOCTTY)
    }

    pub fn exists(&self, name: &str) -> io::Result<bool> {
        match self.pin(name) {
            Ok(_) => Ok(true),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e),
        }
    }

    pub fn delete(&self, name: &str) -> io::Result<()> {
        self.pin(name)?;
        fs::unlinkat(&self.0, name, AtFlags::empty())?;
        self.0.sync_all()
    }

    pub fn replace(
        &self,
        name: &str,
        write: impl FnOnce(&mut File) -> io::Result<()>,
    ) -> io::Result<()> {
        let mut file = File::from(fs::openat(
            &self.0,
            TEMP,
            OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::WRONLY,
            Mode::RUSR | Mode::WUSR,
        )?);
        let publish = || -> io::Result<()> {
            write(&mut file)?;
            file.sync_all()?;
            self.exists(name)?;
            let staged = self.pin(TEMP)?.metadata()?;
            let written = file.metadata()?;
            if (staged.dev(), staged.ino()) != (written.dev(), written.ino()) {
                return Err(ErrorKind::InvalidData.into());
            }
            fs::renameat(&self.0, TEMP, &self.0, name)?;
            Ok(())
        };
        if let Err(error) = publish() {
            let _ = fs::unlinkat(&self.0, TEMP, AtFlags::empty());
            return Err(error);
        }
        self.0.sync_all()
    }
}
